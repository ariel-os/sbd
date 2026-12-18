//! Ariel OS board support crate generation

// Conventions:
// - functions rendering a whole file are named render_<file_name>_<ext>, e.g., `render_target_rs`
// - functions rendering a part of a file are named render_<somename>, e.g., `render_target_rs_init_body`
//
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
};

use anyhow::{Context as _, Result, anyhow};
use camino::Utf8PathBuf;

use crate::{
    filemap::{FileMap, Mode, parse_mode},
    krate::{Crate, DependencyFull},
    laze::{LazeContext, LazeFile},
    parse_sbd_files,
    resources::Resources,
};

use sbd_gen_schema::{
    PinActive, PinLevel, PullResistor, Quirk, SbdFile, SetPinOp, Target,
    common::{StringOrVecString, TOrVecT},
};

// Keep in sync with the macros in ariel-os-hal's `define_peripherals.rs`.
const RESERVED_ALIASES: &[&str] = &[
    "LedPeripherals",
    "ButtonPeripherals",
    "HOST_FACING_UART",
    "HOST_FACING_UART_2",
];

#[derive(argh::FromArgs, Debug)]
#[argh(subcommand, name = "generate-ariel")]
/// generate Ariel OS specific files
pub struct GenerateArielArgs {
    /// the name of the directory containing board descriptions
    #[argh(positional)]
    sbd_dir: String,

    /// operation mode: create|check|update
    #[argh(option, short = 'm', from_str_fn(parse_mode))]
    mode: Option<Mode>,

    /// ariel os boards crate output folder
    #[argh(
        option,
        short = 'o',
        default = "Utf8PathBuf::from(\"ariel-os-boards\")"
    )]
    output: Utf8PathBuf,

    /// name of the Cargo package to generate
    #[argh(option, default = "String::from(\"ariel-os-boards\")")]
    package: String,
}

pub fn generate(args: &GenerateArielArgs) -> Result<()> {
    let sbd_file = parse_sbd_files(args.sbd_dir.as_str())?;
    let mode = args.mode.unwrap_or_default();

    // Render the ariel crate.
    let krate = render_ariel_board_crate(&sbd_file, &args.package)?;

    mode.apply(&args.output, &krate)?;

    Ok(())
}

#[allow(clippy::too_many_lines)]
pub fn render_ariel_board_crate(sbd: &SbdFile, package: &str) -> Result<FileMap> {
    let mut board_crate = Crate::new(package);

    let chips: HashSet<String> = sbd
        .ariel
        .clone()
        .unwrap_or_default()
        .chips
        .iter()
        .flatten()
        .cloned()
        .collect();

    if chips.is_empty() {
        println!("warning: No chips defined for Ariel OS");
    }

    // filter targets with unknown chips
    let targets = sbd
        .targets
        .iter()
        .flatten()
        .filter(|target| {
            if chips.contains(&target.chip) {
                true
            } else {
                println!(
                    "warning: skipping target {}, unknown chip {}",
                    target.name, target.chip
                );
                false
            }
        })
        .cloned()
        .collect::<Vec<_>>();

    if targets.is_empty() {
        println!("warning: No targets defined for Ariel OS");
    }

    // crate
    {
        use crate::krate::workspace;
        board_crate.manifest.package.edition = workspace();
        board_crate.manifest.package.license = workspace();
        board_crate.manifest.package.rust_version = workspace();

        // Write the tool version into the generated manifest.
        {
            let mut metadata_subtable = BTreeMap::new();
            metadata_subtable.insert(
                String::from("version"),
                String::from(env!("CARGO_PKG_VERSION")),
            );

            let mut metadata = BTreeMap::new();
            // Does not use `CARGO_PKG_NAME` in case the package name changes in the future.
            metadata.insert(String::from("sbd-gen"), metadata_subtable);
            board_crate.manifest.package.metadata = metadata;
        }

        // features
        board_crate
            .manifest
            .features
            .insert("no-boards".into(), Vec::new());

        // deps
        board_crate.manifest.dependencies.insert(
            "ariel-os-hal".into(),
            crate::krate::Dependency::Full(DependencyFull {
                workspace: Some(true),
                ..Default::default()
            }),
        );

        board_crate
            .files
            .insert("build.rs".into(), render_build_rs(&targets));

        for target in &targets {
            let target_rs = render_target_rs(target)
                .with_context(|| anyhow!("cannot render {}", target.name))?;
            board_crate
                .files
                .insert(format!("src/{}.rs", target.name).into(), target_rs);
        }

        let mut lib_rs = String::new();
        lib_rs.push_str("// @generated\n\n#![no_std]\n\n");

        lib_rs.push_str(&render_targets_dispatch(&targets));

        board_crate.files.insert("src/lib.rs".into(), lib_rs);
    }

    // laze file
    {
        let mut laze_file = LazeFile::new();
        let mut laze_builders = Vec::new();
        for target in targets {
            let mut target_builder = LazeContext::new(&target.name);
            target_builder.parent = Some(target.chip.clone());
            target_builder.provides.extend(target.flags.clone());
            target_builder.provides.extend(target.ariel.flags.clone());

            if target.has_leds() {
                target_builder.provides.insert("has_leds".into());
            }
            if target.has_switches() {
                target_builder.provides.insert("has_switches".into());
            }
            if target.has_buttons() {
                target_builder.provides.insert("has_buttons".into());
            }
            if target.has_i2c_bus() {
                target_builder.provides.insert("has_i2c_bus".into());
            }
            if target.has_host_facing_uart() {
                target_builder
                    .provides
                    .insert("has_host_facing_uart".into());
            }

            if let Some(swi) = target.ariel.swi {
                target_builder.provides.insert("has_swi".into());

                let config_swi = format!("CONFIG_SWI={swi}");

                target_builder
                    .env
                    .entry("CARGO_ENV".into())
                    .or_insert_with(|| StringOrVecString::VecString(Vec::new()))
                    .push(config_swi);
            }

            // copy over Ariel's global environment
            target_builder.env.extend(target.ariel.global_env.clone());

            laze_builders.push(target_builder);
        }
        laze_file.builders = Some(laze_builders);

        let mut laze_file_str = String::from("# yamllint disable-file\n\n");
        laze_file_str.push_str(&laze_file.to_string().unwrap());

        // add to crate
        board_crate.files.insert("laze.yml".into(), laze_file_str);
    }

    Ok(board_crate.render())
}

fn render_targets_dispatch(targets: &[Target]) -> String {
    let mut s = String::new();

    s.push_str("#[rustfmt::skip]\n");
    s.push_str("cfg_select! {\n");
    for target in targets {
        let target_name = &target.name;
        let _ = writeln!(
            s,
            "context = \"{target_name}\" => {{ include!(\"{target_name}.rs\"); }}"
        );
    }
    s.push_str("_ => {\n");
    s.push_str("    // TODO: handle unexpected context\n");
    s.push_str("}\n");

    s.push_str("}\n");

    s
}

struct RenderTarget<'a> {
    target: &'a Target,
    resources: Resources<'a>,
    // Separate from `resources` so an LED on PA5 can still have `PA5` as an alias.
    type_names: Resources<'a>,
}

impl<'a> RenderTarget<'a> {
    pub fn new(target: &'a Target) -> Self {
        Self {
            target,
            resources: Resources::new(target),
            type_names: Resources::new(target),
        }
    }

    pub fn render_pins(&mut self) -> Result<String> {
        let mut pins = String::new();

        pins.push_str("pub mod pins {\n");
        let target = self.target;

        if target.has_leds()
            || target.has_switches()
            || target.has_uarts()
            || target.has_i2c_bus()
            || target.has_buttons()
        {
            if target.has_leds() {
                pins.push_str(&self.render_led_pins()?);
            }
            if target.has_switches() {
                pins.push_str(&self.render_switches()?);
            }
            if target.has_buttons() {
                pins.push_str(&self.render_buttons()?);
            }
            if target.has_i2c_bus() {
                pins.push_str(&self.render_i2c_buses()?);
            }
            if target.has_uarts() {
                pins.push_str(&self.render_uarts()?);
            }
        }

        pins.push_str("}\n");

        Ok(pins)
    }

    fn render_led_pins(&mut self) -> Result<String> {
        let leds = &self.target.leds;
        let mut leds_rs = String::new();

        leds_rs.push_str("ariel_os_hal::define_leds![\n");

        for (n, led) in leds.iter().enumerate() {
            let name = format!("led{n}");
            self.resources.claim(&led.pin, &name)?;

            let active = to_ariel_level(&led.active);
            let color = led.color.replace(char::is_whitespace, "_");

            let aliases_string = self.format_aliases(&led.aliases, &name)?;

            writeln!(
                leds_rs,
                "{{ field_name: led{n}, type_name: Led{n}, pin: {}, color: {}, active: {}, aliases: [{}] }},",
                led.pin, color, active, aliases_string
            )
            .unwrap();
        }

        leds_rs.push_str("];\n");

        Ok(leds_rs)
    }

    fn render_switches(&mut self) -> Result<String> {
        let switches = &self.target.switches;
        let mut switches_rs = String::new();
        switches_rs.push_str("ariel_os_hal::define_switches![\n");
        for (n, switch) in switches.iter().enumerate() {
            let name = format!("switch{n}");
            let all_pins = match &switch.pins {
                StringOrVecString::String(pin) => std::slice::from_ref(pin),
                StringOrVecString::VecString(pins) => pins.as_slice(),
            };
            let mut pull_resistors = vec![];
            let mut activity_level = vec![];

            for pin in all_pins {
                self.resources.claim(pin, &name)?;
                if all_pins.len() > 1 {
                    // `define_switch!` names the extra structs after the pins.
                    self.type_names.claim(identifier_name(pin), &name)?;
                }
            }

            // Declared resistors and active levels need to stay consistent.
            match (&switch.resistors, &switch.active) {
                (TOrVecT::T(_), TOrVecT::VecT(_)) | (TOrVecT::VecT(_), TOrVecT::T(_)) => {
                    return Err(anyhow!(
                        "`resistors` and `active` need to be specified for every pin"
                    ));
                }
                (TOrVecT::T(r), TOrVecT::T(l)) => {
                    pull_resistors = vec![to_ariel_pull(r)];
                    activity_level = vec![to_ariel_level(l)];
                }
                (TOrVecT::VecT(res), TOrVecT::VecT(levels)) => {
                    if res.len() != levels.len() {
                        return Err(anyhow!(
                            "`resistors` and `active` need to be specified for every pin"
                        ));
                    }
                    pull_resistors.extend(res.iter().map(to_ariel_pull));
                    activity_level.extend(levels.iter().map(to_ariel_level));
                }
            }

            // FIXME: do that during the parsing somehow ?
            if all_pins.len() != pull_resistors.len() || all_pins.len() != activity_level.len() {
                return Err(anyhow!(
                    "All of the pins must have their Pull resistors/activity level specified"
                ));
            }

            let mut pins_string = String::new();
            for ((pin, pull), active) in all_pins.iter().zip(pull_resistors).zip(activity_level) {
                if (pull == "Up" && active == "High") || (pull == "Down" && active == "Low") {
                    return Err(anyhow!(
                        "Conflict between the pull resistor and activity level for pin {pin}"
                    ));
                }
                write!(pins_string, "pin: {pin}, pull: {pull}, active: {active},").unwrap();
            }

            let aliases_string = self.format_aliases(&switch.aliases, &name)?;

            writeln!(
                switches_rs,
                "{{ field_name: switch{n}, type_name: Switch{n}, pins: [{pins_string}], aliases: [{aliases_string}] }},",
            )
            .unwrap();
        }

        switches_rs.push_str("];\n");

        Ok(switches_rs)
    }

    fn render_buttons(&mut self) -> Result<String> {
        let buttons = &self.target.buttons;
        let mut buttons_rs = String::new();
        buttons_rs.push_str("ariel_os_hal::define_buttons![\n");
        for (n, button) in buttons.iter().enumerate() {
            let name = format!("button{n}");

            self.resources.claim(&button.pin, &name)?;

            match (&button.resistor, &button.active) {
                (&PullResistor::PullDown, &PinActive::Low)
                | (&PullResistor::PullUp, &PinActive::High) => {
                    return Err(anyhow!(
                        "Conflict between the pull resistor and activity level for button {name}"
                    ));
                }
                _ => {}
            }
            let aliases_string = self.format_aliases(&button.aliases, &name)?;

            writeln!(
                buttons_rs,
                "{{ field_name: button{n}, type_name: Button{n}, pin: {}, pull: {}, active: {}, aliases: [{aliases_string}] }},",
                button.pin, to_ariel_pull(&button.resistor), to_ariel_level(&button.active),
            )
            .unwrap();
        }

        buttons_rs.push_str("];\n");

        Ok(buttons_rs)
    }

    fn render_uarts(&mut self) -> Result<String> {
        let uarts = &self.target.uarts;
        let mut code = String::new();

        code.push_str("ariel_os_hal::define_uarts![\n");

        for (n, uart) in uarts.iter().enumerate() {
            let name = format!("uart{n}");
            {
                // claim this UART's resources
                // TODO: "by" could be more specific ("claimed by uart FOO as rx_pin" vs "claimed
                // by uart FOO")
                self.resources.claim(&uart.rx_pin, &name)?;
                self.resources.claim(&uart.tx_pin, &name)?;

                if let Some(ref cts_pin) = uart.cts_pin {
                    self.resources.claim(cts_pin, &name)?;
                }
                if let Some(ref rts_pin) = uart.rts_pin {
                    self.resources.claim(rts_pin, &name)?;
                }

                // Note: We claim uart "device" later, after actually figuring out which one to use.
            }

            let Some(device) = uart.possible_peripherals.first() else {
                eprintln!(
                    "warning: No peripheral defined for UART, making it unusable in Ariel output."
                );
                eprintln!("Affected UART: {uart:?}");
                continue;
            };
            if uart.possible_peripherals.len() > 1 {
                eprintln!(
                    "warning: Multiple hardware devices are available, but Ariel OS does not process any but the first."
                );
                eprintln!("Affected UART: {uart:?}");
            }

            // claiming uart "device" here
            self.resources.claim(device, &name)?;

            let aliases_string = self.format_aliases(&uart.aliases, &name)?;
            // Deferring to a macro so that any actual logic in there is handled in the OS where it
            // belongs; this merely processes the data into a format usable there.
            // Note: the name of the uart is not used because rust requires type names to
            // be UpperCamelCase.
            writeln!(
                code,
                "{{ name: Uart{}, device: {}, tx: {}, rx: {}, host_facing: {}, aliases: [{}] }},",
                n, device, uart.tx_pin, uart.rx_pin, uart.host_facing, aliases_string
            )
            .unwrap();
        }

        code.push_str("];\n");

        Ok(code)
    }

    fn render_i2c_buses(&mut self) -> Result<String> {
        let i2c_buses = &self.target.i2c;
        let mut code = String::new();

        // Deferring to a macro so that any actual logic in there is handled in the OS where it
        // belongs; this merely processes the data into a format usable there.
        code.push_str("ariel_os_hal::define_i2c_buses![\n");

        for (n, bus) in i2c_buses.iter().enumerate() {
            let bus_name = format!("i2c{n}");

            self.resources.claim(&bus.sda_pin, &bus_name)?;
            self.resources.claim(&bus.scl_pin, &bus_name)?;

            let Some(peri) = bus.possible_peripherals.first() else {
                eprintln!("warning: No peripheral defined for I2C. This bus won't be processed.");
                eprintln!("Affected I2C: {bus_name:?}");
                continue;
            };
            if bus.possible_peripherals.len() > 1 {
                eprintln!(
                    "warning: Multiple peripherals defined for I2C. Only the first will be processed."
                );
                eprintln!("Affected I2C: {bus_name:?}");
            }

            // claiming i2C peripheral here
            self.resources.claim(peri, &bus_name)?;

            let aliases_string = self.format_aliases(&bus.aliases, &bus_name)?;
            // Note: the name of the i2c bus is not used directly here because rust requires
            // type names to be UpperCamelCase.
            writeln!(
                code,
                "{{ name: I2c{}, peripheral: {}, sda: {}, scl: {}, aliases: [{}] }},",
                n, peri, bus.sda_pin, bus.scl_pin, aliases_string
            )
            .unwrap();
        }
        code.push_str("];\n");

        Ok(code)
    }

    fn format_aliases(&mut self, aliases: &'a [String], name: &str) -> Result<String> {
        let mut aliases_string = String::new();
        for alias in aliases {
            // `syn` skips whitespace and comments and doesn't treat `gen` as a keyword.
            if alias == "gen" || !syn::parse_str::<syn::Ident>(alias).is_ok_and(|id| id == alias) {
                return Err(anyhow!(
                    "expected a single Rust identifier for the alias of {name}, got `{alias}`"
                ));
            }
            // `r#CON0` clashes with `CON0`, but we can't just drop the `r#` from `r#type`.
            let ident = identifier_name(alias);
            if RESERVED_ALIASES.contains(&ident) || is_generated_name(ident) {
                return Err(anyhow!(
                    "`{alias}` is reserved and cannot be used as an alias for {name}"
                ));
            }
            self.type_names.claim(ident, name)?;
            aliases_string.push_str(alias);
            aliases_string.push(',');
        }
        Ok(aliases_string)
    }
}

fn render_target_rs(target: &Target) -> Result<String> {
    let mut render_target = RenderTarget::new(target);
    let pins = render_target.render_pins()?;

    let mut init_body = String::new();
    handle_quirks(target, &mut init_body);

    let target_rs = format!(
        "// @generated\n\n{pins}\n#[allow(unused_variables)]\npub fn init(peripherals: &mut ariel_os_hal::hal::OptionalPeripherals) {{\n{init_body}}}\n"
    );

    Ok(target_rs)
}

pub fn render_build_rs(targets: &[Target]) -> String {
    let mut build_rs = String::new();

    build_rs.push_str("// @generated\n");
    build_rs.push_str("#[rustfmt::skip]\n");
    build_rs.push_str("pub fn main() {\n");

    for target in targets {
        let _ = writeln!(
            build_rs,
            "println!(\"cargo::rustc-check-cfg=cfg(context, values(\\\"{}\\\"))\");",
            target.name
        );
    }

    build_rs.push_str("}\n");

    build_rs
}

fn handle_quirks(target: &Target, init_body: &mut String) {
    for quirk in &target.quirks {
        match quirk {
            Quirk::SetPin(set_pin_op) => {
                handle_set_bin_op(set_pin_op, init_body);
            }
        }
    }
}

fn handle_set_bin_op(set_pin_op: &SetPinOp, init_body: &mut String) {
    let mut code = String::new();
    code.push_str("{\n");
    if let Some(description) = &set_pin_op.description {
        let _ = writeln!(code, "// {description}");
    }

    let _ = writeln!(
        code,
        "let pin = peripherals.{}.take().unwrap();",
        set_pin_op.pin
    );

    let _ = writeln!(
        code,
        "let output = ariel_os_hal::gpio::Output::new(pin, {});",
        match set_pin_op.level {
            PinLevel::High => "ariel_os_hal::gpio::Level::High",
            PinLevel::Low => "ariel_os_hal::gpio::Level::Low",
        }
    );

    code.push_str("    core::mem::forget(output);\n");
    code.push_str("}\n");

    init_body.push_str(&code);
}

fn to_ariel_pull(res: &PullResistor) -> String {
    match res {
        PullResistor::PullDown => String::from("Down"),
        PullResistor::PullUp => String::from("Up"),
        PullResistor::None => String::from("None"),
    }
}

fn to_ariel_level(res: &PinActive) -> String {
    match res {
        PinActive::High => String::from("High"),
        PinActive::Low => String::from("Low"),
    }
}

fn identifier_name(ident: &str) -> &str {
    ident.strip_prefix("r#").unwrap_or(ident)
}

// Reserve `Led1` up front so adding a second LED won't break an existing alias.
fn is_generated_name(alias: &str) -> bool {
    lazy_regex::regex_is_match!(r"^(Led|Switch|Button|I2c|Uart)(0|[1-9][0-9]*)$", alias)
}

#[cfg(test)]
#[must_use]
pub fn test_default_target() -> Target {
    Target {
        name: "test-target".to_string(),
        ariel: sbd_gen_schema::ariel::ArielTargetExt::default(),
        chip: "test-chip".to_string(),
        debugger: None,
        description: None,
        flags: std::collections::BTreeSet::default(),
        include: None,
        // peripheral types
        riot: sbd_gen_schema::riot::RiotTargetExt::default(),
        switches: vec![],
        buttons: vec![],
        leds: vec![],
        uarts: vec![],
        quirks: vec![],
        i2c: vec![],
    }
}

#[test]
fn test_render_uarts() {
    use sbd_gen_schema::Uart;
    let uarts = vec![
        Uart {
            aliases: vec!["CON0".to_string()],
            rx_pin: "PA08".to_owned(),
            tx_pin: "PC99".to_owned(),
            cts_pin: None,
            rts_pin: None,
            possible_peripherals: vec!["UART2".to_owned(), "LEUART0".to_owned()],
            host_facing: false,
        },
        Uart {
            aliases: vec!["VCOM".to_string()],
            rx_pin: "P0_04".to_owned(),
            tx_pin: "P1_23".to_owned(),
            cts_pin: Some("P7.89".to_owned()),
            rts_pin: Some("D5".to_owned()),
            possible_peripherals: vec!["UART1".to_owned(), "LEUART0".to_owned()],
            host_facing: true,
        },
    ];

    let target = Target {
        uarts,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    let rendered = render_target.render_uarts().unwrap();
    assert_eq!(
        rendered,
        "ariel_os_hal::define_uarts![
{ name: Uart0, device: UART2, tx: PC99, rx: PA08, host_facing: false, aliases: [CON0,] },
{ name: Uart1, device: UART1, tx: P1_23, rx: P0_04, host_facing: true, aliases: [VCOM,] },
];
"
    );
}

#[test]
fn test_render_switches_failure_pins_length_mismatch() {
    use sbd_gen_schema::switches::Switch;

    let switches = vec![Switch {
        aliases: vec![],
        pins: StringOrVecString::VecString(vec!["P0".to_string(), "P1".to_string()]),
        resistors: TOrVecT::T(PullResistor::PullUp),
        active: TOrVecT::T(PinActive::Low),
    }];

    let target = Target {
        switches,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    assert!(render_target.render_switches().is_err());
}

#[test]
fn test_render_switches_failure_resistors_length_mismatch() {
    use sbd_gen_schema::switches::Switch;

    let switches = vec![Switch {
        aliases: vec![],
        pins: StringOrVecString::VecString(vec![
            "P0".to_string(),
            "P1".to_string(),
            "P2".to_string(),
        ]),
        resistors: TOrVecT::VecT(vec![PullResistor::PullUp, PullResistor::None]),
        active: TOrVecT::VecT(vec![PinActive::Low, PinActive::Low, PinActive::Low]),
    }];

    let target = Target {
        switches,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    assert!(render_target.render_switches().is_err());
}

#[test]
fn test_render_buttons_failure_conflict_resistor_active_level() {
    use sbd_gen_schema::switches::Button;

    let buttons = vec![Button {
        aliases: vec![],
        pin: "P0".to_string(),
        resistor: PullResistor::PullDown,
        active: PinActive::Low,
    }];

    let target = Target {
        buttons,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    assert!(render_target.render_buttons().is_err());
}

#[test]
fn test_alias_must_be_one_rust_identifier() {
    let target = test_default_target();
    for alias in [
        "",
        "Test 1",
        " Test",
        "CON-0",
        "CON0,Led0",
        "CON0/**/",
        "0CON",
        "_",
        "type",
        "gen",
    ] {
        let aliases = [alias.to_owned()];
        let error = RenderTarget::new(&target)
            .format_aliases(&aliases, "led0")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("expected a single Rust identifier for the alias of led0, got `{alias}`")
        );
    }
}

#[test]
fn test_render_pins_failure_duplicate_alias() {
    use sbd_gen_schema::{Uart, switches::Button};

    let buttons = vec![Button {
        aliases: vec!["CON0".to_string()],
        pin: "P0".to_string(),
        resistor: PullResistor::PullUp,
        active: PinActive::Low,
    }];
    let uarts = vec![Uart {
        aliases: vec!["CON0".to_string()],
        rx_pin: "P1".to_owned(),
        tx_pin: "P2".to_owned(),
        cts_pin: None,
        rts_pin: None,
        possible_peripherals: vec!["UART0".to_owned()],
        host_facing: false,
    }];

    let target = Target {
        buttons,
        uarts,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    let error = render_target.render_pins().unwrap_err();
    assert_eq!(
        error.to_string(),
        "`uart0` wants to claim `CON0` but that is already used by `button0`"
    );
}

#[test]
fn test_render_pins_failure_reserved_alias() {
    use sbd_gen_schema::Uart;

    for alias in [
        "HOST_FACING_UART",
        "HOST_FACING_UART_2",
        "LedPeripherals",
        "ButtonPeripherals",
        "r#HOST_FACING_UART",
    ] {
        let uarts = vec![Uart {
            aliases: vec![alias.to_owned()],
            rx_pin: "P1".to_owned(),
            tx_pin: "P2".to_owned(),
            cts_pin: None,
            rts_pin: None,
            possible_peripherals: vec!["UART0".to_owned()],
            host_facing: true,
        }];

        let target = Target {
            uarts,
            ..test_default_target()
        };

        let mut render_target = RenderTarget::new(&target);

        let error = render_target.render_pins().unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("`{alias}` is reserved and cannot be used as an alias for uart0")
        );
    }
}

#[test]
fn test_format_alias_failure_generated_name() {
    let target = test_default_target();
    for alias in ["Led0", "Switch1", "Button2", "I2c3", "Uart10", "r#Led0"] {
        let aliases = [alias.to_owned()];
        assert!(
            RenderTarget::new(&target)
                .format_aliases(&aliases, "led0")
                .is_err(),
            "accepted reserved alias `{alias}`"
        );
    }
}

#[test]
fn test_format_alias_similar_to_generated_name() {
    let aliases = [
        "Uart",
        "UartA",
        "Uart0Debug",
        "LED0",
        "ArduinoI2c",
        "Led01",
        "Uart00",
        "r#type",
    ]
    .map(String::from);
    let target = test_default_target();
    let mut render_target = RenderTarget::new(&target);

    assert_eq!(
        render_target.format_aliases(&aliases, "uart0").unwrap(),
        "Uart,UartA,Uart0Debug,LED0,ArduinoI2c,Led01,Uart00,r#type,"
    );
}

#[test]
fn test_raw_and_plain_aliases_collide() {
    let target = test_default_target();
    for pair in [["CON0", "r#CON0"], ["r#CON0", "CON0"]] {
        let aliases = pair.map(String::from);
        let error = RenderTarget::new(&target)
            .format_aliases(&aliases, "uart0")
            .unwrap_err();
        assert!(error.to_string().contains("already used by `uart0`"));
    }
}

#[test]
fn test_only_multi_pin_switches_reserve_pin_names() {
    use sbd_gen_schema::{Led, switches::Switch};

    let mut target = Target {
        leds: vec![Led {
            pin: "P0".into(),
            color: "red".into(),
            active: PinActive::High,
            aliases: vec!["P0".into(), "P1".into()],
        }],
        switches: vec![Switch {
            pins: StringOrVecString::VecString(vec!["P1".into()]),
            resistors: TOrVecT::T(PullResistor::None),
            active: TOrVecT::T(PinActive::Low),
            aliases: vec![],
        }],
        ..test_default_target()
    };
    RenderTarget::new(&target).render_pins().unwrap();

    let switch = &mut target.switches[0];
    switch.pins.push("P2".into());
    switch.resistors.push(PullResistor::None);
    switch.active.push(PinActive::Low);
    let error = RenderTarget::new(&target).render_pins().unwrap_err();
    assert_eq!(
        error.to_string(),
        "`switch0` wants to claim `P1` but that is already used by `led0`"
    );

    target.leds[0].aliases.clear();
    target.switches[0].aliases.push("r#P2".into());
    let error = RenderTarget::new(&target).render_pins().unwrap_err();
    assert!(error.to_string().contains("already used by `switch0`"));
}
