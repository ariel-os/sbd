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
    devices::Device,
};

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
            let devices = devices_for_target(sbd.devices.as_deref().unwrap_or(&[]), target);
            let target_rs = render_target_rs(target, devices)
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
            if target.has_spi_bus() {
                target_builder.provides.insert("has_spi_bus".into());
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

/// Filters [`SbdFile::devices`] down to the ones reachable from `target`:
/// those whose resolved bus alias (direct `spi_bus`/`i2c.bus`, or any
/// `variants` entry's) matches one of `target`'s own bus aliases.
///
/// A device whose alias matches more than one target's bus list (a
/// physically shared bus, e.g. two cores of one `SoC` with per-core GPIO
/// numbering for the same net) is returned for each matching target, so it
/// gets rendered into each target's own generated file independently.
fn devices_for_target(all_devices: &[Device], target: &Target) -> Vec<Device> {
    let target_aliases = target.bus_aliases();
    all_devices
        .iter()
        .filter(|device| device.board == target.board())
        .filter(|device| device_bus_aliases(device).any(|alias| target_aliases.contains(alias)))
        .cloned()
        .collect()
}

/// The bus alias(es) a device could resolve to: its direct `spi_bus`/
/// `i2c.bus` if set, else each `variants` entry's.
fn device_bus_aliases(device: &Device) -> impl Iterator<Item = &str> {
    let direct = device
        .spi_bus
        .as_deref()
        .into_iter()
        .chain(device.i2c.as_ref().map(|c| c.bus.as_str()));
    let variants = device.variants.iter().flat_map(|v| {
        v.spi_bus
            .as_deref()
            .into_iter()
            .chain(v.i2c.as_ref().map(|c| c.bus.as_str()))
    });
    direct.chain(variants)
}

struct RenderTarget<'a> {
    target: &'a Target,
    resources: Resources,
    /// Devices reachable from this target (see [`devices_for_target`]),
    /// filtered and set by the caller before rendering.
    devices: Vec<Device>,
}

impl<'a> RenderTarget<'a> {
    pub fn new(target: &'a Target) -> Self {
        let resources = Resources::new(target);
        Self {
            target,
            resources,
            devices: Vec::new(),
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
            || target.has_spi_bus()
            || !self.devices.is_empty()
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
            if target.has_spi_bus() {
                pins.push_str(&self.render_spi_buses()?);
            }
            // Devices are declared once at the SbdFile level (not nested
            // under their bus or a single target -- see
            // `devices_for_target`), so rendered once here after both bus
            // kinds, rather than being triggered from within
            // render_spi_buses/render_i2c_buses.
            if !self.devices.is_empty() {
                pins.push_str(&self.render_devices()?);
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

            let aliases_string = format_aliases(&led.aliases, &name)?;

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
            let mut all_pins: Vec<String> = vec![];
            let mut pull_resistors = vec![];
            let mut activity_level = vec![];

            match &switch.pins {
                StringOrVecString::String(pin) => {
                    self.resources.claim(pin, &name)?;
                    all_pins.push(pin.clone());
                }
                StringOrVecString::VecString(pins) => {
                    for pin in pins {
                        self.resources.claim(pin, &name)?;
                        all_pins.push(pin.clone());
                    }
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

            let aliases_string = format_aliases(&switch.aliases, &name)?;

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
            let aliases_string = format_aliases(&button.aliases, &name)?;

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

    fn render_spi_buses(&mut self) -> Result<String> {
        let spi_buses = &self.target.spi;
        let mut code = String::new();

        // Deferring to a macro so that any actual logic in there is handled in the OS where it
        // belongs; this merely processes the data into a format usable there.
        code.push_str("ariel_os_hal::define_spi_buses![\n");

        for (n, bus) in spi_buses.iter().enumerate() {
            let bus_name = format!("spi{n}");

            self.resources.claim(&bus.miso, &bus_name)?;
            self.resources.claim(&bus.mosi, &bus_name)?;
            self.resources.claim(&bus.sck, &bus_name)?;

            let Some(peri) = bus.possible_peripherals.first() else {
                eprintln!("warning: No peripheral defined for SPI. This bus won't be processed.");
                eprintln!("Affected SPI: {bus_name:?}");
                continue;
            };
            if bus.possible_peripherals.len() > 1 {
                eprintln!(
                    "warning: Multiple peripherals defined for SPI. Only the first will be processed."
                );
                eprintln!("Affected SPI: {bus_name:?}");
            }

            self.resources.claim(peri, &bus_name)?;

            let aliases_string = format_aliases(&bus.aliases, &bus_name)?;

            // Note: the name of the spi bus is not used directly here because rust requires
            // type names to be UpperCamelCase.
            writeln!(
                code,
                "{{ name: Spi{n}, peripheral: {}, miso: {}, mosi: {}, sck: {}, aliases: [{}] }},",
                peri, bus.miso, bus.mosi, bus.sck, aliases_string
            )
            .unwrap();
        }

        code.push_str("];\n");

        Ok(code)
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

            // Deferring to a macro so that any actual logic in there is handled in the OS where it
            // belongs; this merely processes the data into a format usable there.
            // Note: the name of the uart is not used because rust requires type names to
            // be UpperCamelCase.
            writeln!(
                code,
                "{{ name: Uart{}, device: {}, tx: {}, rx: {}, host_facing: {} }},",
                n, device, uart.tx_pin, uart.rx_pin, uart.host_facing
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

            let aliases_string = format_aliases(&bus.aliases, &bus_name)?;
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

    /// Devices reachable from this target, from the file-level `devices:`
    /// list (see [`sbd_gen_schema::devices`] and [`devices_for_target`]).
    ///
    /// `self.devices` has already been filtered down to this target's own
    /// matches by `devices_for_target` before this is called; here we just
    /// pick the first resolvable `variants` entry (warning if more than one
    /// resolves) and render it. Does not yet reject a device that sets both
    /// a direct connection and `variants`.
    fn render_devices(&mut self) -> Result<String> {
        // Map each bus alias to its generated Rust-facing name (SpiN/I2cN),
        // since devices reference buses by alias, not by nesting under them.
        let mut spi_bus_names: BTreeMap<&str, String> = BTreeMap::new();
        for (n, bus) in self.target.spi.iter().enumerate() {
            for alias in &bus.aliases {
                spi_bus_names.insert(alias, format!("Spi{n}"));
            }
        }
        let mut i2c_bus_names: BTreeMap<&str, String> = BTreeMap::new();
        for (n, bus) in self.target.i2c.iter().enumerate() {
            for alias in &bus.aliases {
                i2c_bus_names.insert(alias, format!("I2c{n}"));
            }
        }

        let mut spi_code = String::new();
        let mut i2c_code = String::new();

        let devices = &self.devices;
        for (n, device) in devices.iter().enumerate() {
            let device_name = format!("device{n}");
            let device_type = device.type_.replace(char::is_whitespace, "_");
            let aliases_string = format_aliases(&device.aliases, &device_name)?;

            // Resolve this device's connection: direct spi_bus/i2c, or (if
            // present) the first variant whose bus alias actually resolves --
            // mirroring the existing "multiple possible peripherals, take the
            // first and warn" convention used for UART/I2C peripheral choice.
            let (spi_bus, i2c_conn) = if device.variants.is_empty() {
                (device.spi_bus.as_deref(), device.i2c.as_ref())
            } else {
                if device.variants.len() > 1 {
                    eprintln!(
                        "warning: Multiple variants defined for device. Only the first will be processed."
                    );
                    eprintln!("Affected device: {device_name:?}");
                }
                let variant = &device.variants[0];
                (variant.spi_bus.as_deref(), variant.i2c.as_ref())
            };

            let pins_string = format_kv_map(&device.pins);
            let config_string = format_kv_map(&device.config);
            for pin in device.pins.values() {
                self.resources.claim(pin, &device_name)?;
            }

            if let Some(alias) = spi_bus {
                let Some(bus) = spi_bus_names.get(alias) else {
                    eprintln!(
                        "warning: device {device_name:?} references unknown spi_bus {alias:?}; skipping"
                    );
                    continue;
                };
                writeln!(
                    spi_code,
                    "{{ name: Device{n}, bus: {bus}, type_: {device_type}, \
                     pins: [{pins_string}], config: [{config_string}], aliases: [{aliases_string}] }},",
                )
                .unwrap();
            } else if let Some(conn) = i2c_conn {
                let Some(bus) = i2c_bus_names.get(conn.bus.as_str()) else {
                    eprintln!(
                        "warning: device {device_name:?} references unknown i2c bus {:?}; skipping",
                        conn.bus
                    );
                    continue;
                };
                writeln!(
                    i2c_code,
                    "{{ name: Device{n}, bus: {bus}, type_: {device_type}, address: {}, \
                     pins: [{pins_string}], config: [{config_string}], aliases: [{aliases_string}] }},",
                    conn.address,
                )
                .unwrap();
            } else {
                eprintln!(
                    "warning: device {device_name:?} has no spi_bus/i2c connection (and no usable variant); skipping"
                );
            }
        }

        let mut code = String::new();
        if !spi_code.is_empty() {
            code.push_str("ariel_os_hal::define_spi_devices![\n");
            code.push_str(&spi_code);
            code.push_str("];\n");
        }
        if !i2c_code.is_empty() {
            code.push_str("ariel_os_hal::define_i2c_devices![\n");
            code.push_str(&i2c_code);
            code.push_str("];\n");
        }

        Ok(code)
    }
}

fn render_target_rs(target: &Target, devices: Vec<Device>) -> Result<String> {
    let mut render_target = RenderTarget::new(target);
    render_target.devices = devices;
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

fn format_aliases(aliases: &Vec<String>, name: &str) -> Result<String> {
    let mut aliases_string = String::new();
    for alias in aliases {
        if alias.contains(char::is_whitespace) {
            return Err(anyhow!(
                "Aliases cannot contain whitespaces. Using {alias} as an alias for {name} is forbidden"
            ));
        }
        aliases_string.push_str(alias);
        aliases_string.push(',');
    }
    Ok(aliases_string)
}

/// Renders a `BTreeMap<String, String>` (e.g. a device's `pins`/`config`) as
/// bracketed `key: value,` tokens, matching the bare-token convention used
/// elsewhere in this file (e.g. pin names, colors).
///
/// Used by [`RenderTarget::render_devices`].
fn format_kv_map(map: &BTreeMap<String, String>) -> String {
    let mut s = String::new();
    for (key, value) in map {
        write!(s, "{key}: {value}, ").unwrap();
    }
    s
}

#[cfg(test)]
#[must_use]
pub fn test_default_target() -> Target {
    Target {
        name: "test-target".to_string(),
        board: None,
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
        spi: Vec::new(),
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
{ name: Uart0, device: UART2, tx: PC99, rx: PA08, host_facing: false },
{ name: Uart1, device: UART1, tx: P1_23, rx: P0_04, host_facing: true },
];
"
    );
}

#[test]
fn test_render_spi_buses() {
    use sbd_gen_schema::SpiBus;

    let spi = vec![SpiBus {
        aliases: vec!["spi0".to_string()],
        miso: "P0_28".to_owned(),
        mosi: "P0_29".to_owned(),
        sck: "P0_27".to_owned(),
        possible_peripherals: vec!["SPI3".to_owned()],
    }];

    let target = Target {
        spi,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);

    let rendered = render_target.render_spi_buses().unwrap();
    assert_eq!(
        rendered,
        "ariel_os_hal::define_spi_buses![
{ name: Spi0, peripheral: SPI3, miso: P0_28, mosi: P0_29, sck: P0_27, aliases: [spi0,] },
];
"
    );
}

// Devices are declared once at the SbdFile level, not nested under their
// bus or a single target. Uses three real-world examples: a Wiznet W5500
// (SPI, with generic pins/config), the ST B-L475E-IOT01A's onboard sensor
// bus, and the nRF9160-DK's PCAL6408A I/O expander.
#[test]
fn test_render_devices() {
    use sbd_gen_schema::{
        SpiBus,
        devices::{Device, I2cConnection},
        i2c::I2cBus,
    };

    let spi = vec![SpiBus {
        aliases: vec!["WiznetSpi".to_string()],
        miso: "GPIO12".to_owned(),
        mosi: "GPIO11".to_owned(),
        sck: "GPIO13".to_owned(),
        possible_peripherals: vec!["SPI0".to_owned()],
    }];

    let i2c = vec![
        I2cBus {
            scl_pin: "PB10".to_owned(),
            sda_pin: "PB11".to_owned(),
            aliases: vec!["SensorI2c".to_string()],
            possible_peripherals: vec!["I2C2".to_owned()],
        },
        I2cBus {
            scl_pin: "P0_31".to_owned(),
            sda_pin: "P0_30".to_owned(),
            aliases: vec!["ExpanderI2c".to_string()],
            possible_peripherals: vec!["SERIAL0".to_owned(), "SERIAL1".to_owned()],
        },
    ];

    let devices = vec![
        // A Wiznet W5500 ethernet MAC/PHY on SPI.
        Device {
            name: "eth".to_owned(),
            board: "test-target".to_owned(),
            type_: "wiznet_ethernet_mac_phy_spi".to_owned(),
            aliases: vec!["eth".to_string()],
            spi_bus: Some("WiznetSpi".to_owned()),
            i2c: None,
            variants: vec![],
            pins: std::collections::BTreeMap::from([
                ("cs".to_string(), "GPIO14".to_string()),
                ("reset".to_string(), "GPIO9".to_string()),
                ("int".to_string(), "GPIO10".to_string()),
            ]),
            config: std::collections::BTreeMap::from([(
                "mac_address".to_string(),
                "aa:bb:cc:dd:ee:ff".to_string(),
            )]),
            downstream_i2c_buses: vec![],
        },
        Device {
            name: "humidity_temp".to_owned(),
            board: "test-target".to_owned(),
            type_: "hts221".to_owned(),
            aliases: vec!["humidity_temp".to_string()],
            spi_bus: None,
            i2c: Some(I2cConnection {
                bus: "SensorI2c".to_owned(),
                address: "0x5F".to_owned(),
            }),
            variants: vec![],
            pins: std::collections::BTreeMap::new(),
            config: std::collections::BTreeMap::new(),
            downstream_i2c_buses: vec![],
        },
        Device {
            name: "io_expander".to_owned(),
            board: "test-target".to_owned(),
            type_: "pcal6408a".to_owned(),
            aliases: vec!["io_expander".to_string()],
            spi_bus: None,
            i2c: Some(I2cConnection {
                bus: "ExpanderI2c".to_owned(),
                address: "0x20".to_owned(),
            }),
            variants: vec![],
            pins: std::collections::BTreeMap::from([("enable".to_string(), "P0_14".to_string())]),
            config: std::collections::BTreeMap::new(),
            downstream_i2c_buses: vec![],
        },
    ];

    let target = Target {
        spi,
        i2c,
        ..test_default_target()
    };

    let mut render_target = RenderTarget::new(&target);
    render_target.devices = devices;

    let rendered = render_target.render_devices().unwrap();
    assert_eq!(
        rendered,
        "ariel_os_hal::define_spi_devices![
{ name: Device0, bus: Spi0, type_: wiznet_ethernet_mac_phy_spi, pins: [cs: GPIO14, int: GPIO10, reset: GPIO9, ], config: [mac_address: aa:bb:cc:dd:ee:ff, ], aliases: [eth,] },
];
ariel_os_hal::define_i2c_devices![
{ name: Device1, bus: I2c0, type_: hts221, address: 0x5F, pins: [], config: [], aliases: [humidity_temp,] },
{ name: Device2, bus: I2c1, type_: pcal6408a, address: 0x20, pins: [enable: P0_14, ], config: [], aliases: [io_expander,] },
];
"
    );
}

// Mirrors nordic-thingy-91-x.yaml: two targets (two cores of one `SoC`),
// sharing an explicit `board:`, each declare their own I2C bus aliased
// `QwiicI2c` with different pins for what is electrically the same net. A
// device declared once (at the SbdFile level) referencing that alias
// should resolve against both of that board's targets independently,
// without needing to be duplicated per target.
//
// Also covers the real bug this surfaced when tested against the actual
// fleet: `QwiicI2c`/`ArduinoI2c` are generic connector aliases genuinely
// reused by *unrelated* boards (e.g. arduino-uno-q also has a `QwiicI2c`
// bus) -- matching by alias alone would have cross-wired the device onto
// that unrelated board too. `board` scoping is what prevents that.
#[test]
fn test_devices_for_target_shared_bus_across_targets() {
    use sbd_gen_schema::{
        devices::{Device, I2cConnection},
        i2c::I2cBus,
    };

    let target_nrf9151 = Target {
        name: "nordic-thingy-91-x-nrf9151".to_owned(),
        board: Some("nordic-thingy-91-x".to_owned()),
        i2c: vec![I2cBus {
            scl_pin: "P0_08".to_owned(),
            sda_pin: "P0_09".to_owned(),
            aliases: vec!["QwiicI2c".to_string()],
            possible_peripherals: vec!["SERIAL0".to_owned()],
        }],
        ..test_default_target()
    };
    let target_nrf5340_app = Target {
        name: "nordic-thingy-91-x-nrf5340-app".to_owned(),
        board: Some("nordic-thingy-91-x".to_owned()),
        i2c: vec![I2cBus {
            scl_pin: "P1_02".to_owned(),
            sda_pin: "P1_03".to_owned(),
            aliases: vec!["QwiicI2c".to_string()],
            possible_peripherals: vec!["SERIAL0".to_owned()],
        }],
        ..test_default_target()
    };

    // An unrelated board (own `name`, no explicit `board:` so it defaults
    // to its own name) that happens to reuse the same `QwiicI2c` alias --
    // the real arduino-uno-q scenario.
    let target_unrelated_board = Target {
        name: "arduino-uno-q".to_owned(),
        i2c: vec![I2cBus {
            scl_pin: "PD12".to_owned(),
            sda_pin: "PD13".to_owned(),
            aliases: vec!["QwiicI2c".to_string()],
            possible_peripherals: vec!["I2C4".to_owned()],
        }],
        ..test_default_target()
    };

    let devices = vec![Device {
        name: "nordic-thingy-91-x-env-sensor".to_owned(),
        board: "nordic-thingy-91-x".to_owned(),
        type_: "bme680".to_owned(),
        aliases: vec!["env_sensor".to_string()],
        spi_bus: None,
        i2c: Some(I2cConnection {
            bus: "QwiicI2c".to_owned(),
            address: "0x76".to_owned(),
        }),
        variants: vec![],
        pins: std::collections::BTreeMap::new(),
        config: std::collections::BTreeMap::new(),
        downstream_i2c_buses: vec![],
    }];

    // The same device entry resolves against both of its own board's
    // targets independently.
    assert_eq!(devices_for_target(&devices, &target_nrf9151).len(), 1);
    assert_eq!(devices_for_target(&devices, &target_nrf5340_app).len(), 1);

    // A different board with a matching alias but a different `board`
    // does NOT see the device.
    assert!(devices_for_target(&devices, &target_unrelated_board).is_empty());

    // A target with no matching bus alias (and not even the right board)
    // sees nothing either.
    let target_without_bus = test_default_target();
    assert!(devices_for_target(&devices, &target_without_bus).is_empty());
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
fn test_format_alias_failure() {
    let aliases = vec!["Test 1".to_string()];

    assert!(format_aliases(&aliases, "").is_err());
}
