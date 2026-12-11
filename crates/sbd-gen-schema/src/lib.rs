pub mod ariel;
pub mod common;
pub mod devices;
pub mod i2c;
pub mod riot;
pub mod switches;

use std::collections::BTreeSet;

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_with::{KeyValueMap, serde_as};

use crate::{
    ariel::{Ariel, ArielTargetExt},
    common::StringOrVecString,
    devices::Device,
    i2c::I2cBus,
    riot::{Riot, RiotTargetExt},
    switches::{Button, Switch},
};

const fn default_version() -> Version {
    semver::Version::new(0, 2, 0)
}

/// Returns the used schema version.
///
/// - If the new schema adds new functionality but doesn't break old schema files: only a non-SemVer-breaking bump is required
/// - Otherwise, this needs a SemVer-breaking bump.
///
/// In both cases, the schema version must be updated accordingly.
#[must_use]
pub const fn schema_version() -> Version {
    // Not yet bumped for the devices: addition below. I2C's own addition
    // bumped 0.4.0->0.4.1 (additive, non-breaking); this is similarly
    // additive.
    semver::Version::new(0, 5, 0)
}

#[serde_as]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SbdFile {
    #[serde(default = "default_version")]
    pub version: Version,
    pub include: Option<Vec<String>>,
    #[serde_as(as = "Option<KeyValueMap<_>>")]
    pub targets: Option<Vec<Target>>,
    pub ariel: Option<Ariel>,
    pub riot: Option<Riot>,
    pub description: Option<String>,
    /// Devices attached to a bus (currently SPI or I2C), declared once at
    /// the file level rather than per [`Target`], keyed by
    /// [`crate::devices::Device::name`] (same convention as `targets:`).
    ///
    /// This must be a keyed map, not a plain list: `sbd-gen` merges every
    /// board's own YAML file into one `SbdFile` via a generic YAML-level
    /// merge that only recurses into mappings, so each device needs a key
    /// that's unique across the whole fleet for that merge to combine
    /// (rather than silently overwrite) every board's devices.
    ///
    /// A device's bus reference (`spi_bus`/`i2c.bus`, directly or via
    /// `variants`) is resolved independently against every target's bus
    /// list, not just one: a target can see a device if (and only if) it
    /// declares a bus whose alias matches the device's reference. This is
    /// what lets a board with multiple MCUs sharing one physical bus (e.g.
    /// two cores of one `SoC`, each with their own GPIO numbering for what is
    /// electrically the same net) describe that bus's devices once instead
    /// of once per target. See [`crate::devices`].
    #[serde_as(as = "Option<KeyValueMap<_>>")]
    pub devices: Option<Vec<Device>>,
}

#[serde_as]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(rename = "$key$")]
    pub name: String,
    /// Groups targets that are co-present on the same physical board (e.g.
    /// the two cores of one `SoC`, or two separate chips soldered to one
    /// PCB), so a [`crate::devices::Device`] can declare which board's
    /// targets it's scoped to without being matched against an unrelated
    /// board that happens to reuse the same bus alias (e.g. a generic
    /// connector name like `QwiicI2c`).
    ///
    /// Defaults to this target's own `name` when omitted, which is
    /// correct for the common case of a board with exactly one target and
    /// needs no changes to any existing single-target board file. A board
    /// with more than one target that wants [`SbdFile::devices`] shared
    /// across them must set this explicitly (and identically) on each of
    /// its targets. See [`Target::board`].
    pub board: Option<String>,
    pub chip: String,
    pub description: Option<String>,
    pub include: Option<Vec<String>>,
    #[serde(default)]
    pub flags: BTreeSet<String>,
    #[serde(default)]
    pub quirks: Vec<Quirk>,
    #[serde(default)]
    pub ariel: ArielTargetExt,
    #[serde(default)]
    pub riot: RiotTargetExt,
    pub debugger: Option<Debugger>,

    // peripheral types
    #[serde(default)]
    pub leds: Vec<Led>,
    /// Push buttons present on the board
    #[serde(default)]
    pub buttons: Vec<Button>,
    /// Toggle switches, jumper switches, DIP switches
    /// and other less common switches.
    #[serde(default)]
    pub switches: Vec<Switch>,
    #[serde(default)]
    pub i2c: Vec<I2cBus>,
    #[serde(default)]
    pub uarts: Vec<Uart>,
    #[serde(default)]
    pub spi: Vec<SpiBus>,
}

impl Target {
    /// This target's physical board grouping: the explicit `board:` field
    /// if set, else its own `name`. See the field's doc comment.
    #[must_use]
    pub fn board(&self) -> &str {
        self.board.as_deref().unwrap_or(&self.name)
    }

    #[must_use]
    pub fn has_leds(&self) -> bool {
        !self.leds.is_empty()
    }

    #[must_use]
    pub fn has_buttons(&self) -> bool {
        !self.buttons.is_empty()
    }

    #[must_use]
    pub fn has_switches(&self) -> bool {
        !self.switches.is_empty()
    }

    /// Returns true if there are any I2C bus listed for this board.
    #[must_use]
    pub fn has_i2c_bus(&self) -> bool {
        !self.i2c.is_empty()
    }

    #[must_use]
    pub fn has_spi_bus(&self) -> bool {
        !self.spi.is_empty()
    }

    /// Returns the set of bus aliases this target exposes, across both SPI
    /// and I2C. Used to resolve [`SbdFile::devices`] (declared at the file
    /// level) against each target independently.
    #[must_use]
    pub fn bus_aliases(&self) -> BTreeSet<&str> {
        self.spi
            .iter()
            .flat_map(|bus| bus.aliases.iter())
            .chain(self.i2c.iter().flat_map(|bus| bus.aliases.iter()))
            .map(String::as_str)
            .collect()
    }

    /// Returns true if there are any UARTs listed for this board.
    #[must_use]
    pub fn has_uarts(&self) -> bool {
        !self.uarts.is_empty()
    }

    /// Returns true if there are any UARTs listed for this board that have the
    /// [`Uart::host_facing`] property.
    #[must_use]
    pub fn has_host_facing_uart(&self) -> bool {
        self.uarts.iter().any(|u| u.host_facing)
    }
}

/// Simple monocolor LED.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Led {
    /// Pin that is connected to the MCU.
    pub pin: String,
    /// Color of the LED.
    pub color: String,
    /// Active level of the LED.
    pub active: PinActive,
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// Presence or absence of a PullUp/Down resistor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PullResistor {
    #[serde(rename = "pullup")]
    PullUp,
    #[serde(rename = "pulldown")]
    PullDown,
    #[serde(rename = "none")]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PinActive {
    #[serde(rename = "high")]
    High,
    #[serde(rename = "low")]
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "snake_case")]
#[serde(tag = "type")]
pub enum Quirk {
    SetPin(SetPinOp),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetPinOp {
    pub description: Option<String>,
    pub pin: String,
    pub level: PinLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "snake_case")]
pub enum PinLevel {
    #[default]
    High,
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Debugger {
    #[serde(rename = "type")]
    pub type_: String,
    pub uart: Option<Uart>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Uart {
    #[serde(default)]
    pub aliases: Vec<String>,
    pub rx_pin: String,
    pub tx_pin: String,
    pub cts_pin: Option<String>,
    pub rts_pin: Option<String>,
    /// Peripheral device names, any of which is fundamentally available to serve this connection
    /// as the peripheral that takes control of the TX and RX pins.
    ///
    /// # Usage
    ///
    /// All items in the list are peripheral names of the MCU for which the UART interface is
    /// implemented. For example, on EFM32, a pin combination might be configurable either using
    /// `LEUART0` or `USART1`, in which case those are given as values.
    ///
    /// On some OSes and platforms (e. g., at the time of writing, in Ariel OS on nRF devices),
    /// using that device name might entail using companion peripherals that are statically
    /// selected (e. g. `UARTE0` being bundled with `TIMER4`, `PPI_CH14`, `PPI_CH15` and
    /// `PPI_GROUP5`). This is an implementation detail of the OS; the name in this list is still
    /// only the name of the one peripheral that performs the UART functionality.
    ///
    /// # Future development
    ///
    /// When future versions of `sbd` or the OSes consuming this file learn to process per-MCU
    /// information, this field might go away. Instead, the possible peripherals might be deduced
    /// purely from the MCU's peripheral mapping and the `*_pin` values.
    ///
    /// When multiple UARTs are in use in an application and their possible peripherals overlap,
    /// deciding which of the choices to take is a [hard problem]. When none of the peripherals are
    /// available, the OS's mechanism of choosing a peripheral may need enhancing: For example,
    /// Ariel OS (at the time of writing) only selects the first peripheral. Future versions might
    /// pick the first one that has not previously been taken, and ideally, a static choice would
    /// be made at build time solving the satisfiability problem.
    ///
    /// When no peripheral is given, or all are used for other purposes, the OS may fall back to
    /// bit-banging operation; currently, they do not.
    ///
    /// [hard problem]: https://en.wikipedia.org/wiki/Boolean_satisfiability_problem
    #[serde(default)]
    pub possible_peripherals: Vec<String>,

    /// Set if the board supports using it with a host system (e.g. the build host), and this UART
    /// would typically face that system.
    ///
    /// For example, this is set on boards with built-in programmers on UARTs that are exposed by
    /// the programmer as USB serial devices. Typical applications querying this are tools that
    /// report debug or measurement data.
    #[serde(default)]
    pub host_facing: bool,
}

/// Represents the MCU side of an SPI bus.
///
/// Devices on this bus are not nested here -- see [`crate::devices::Device`],
/// which references a bus by its `aliases` entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiBus {
    #[serde(default)]
    pub aliases: Vec<String>,
    pub miso: String,
    pub mosi: String,
    pub sck: String,
    /// List of possible MCU SPI controller peripherals usable for this bus.
    ///
    /// See [`Uart::possible_peripherals`] for the full rationale: the pins
    /// alone don't always determine which peripheral drives them, so this
    /// lets the board declare every peripheral that's electrically valid,
    /// deferring the actual pick to codegen.
    #[serde(default)]
    pub possible_peripherals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SbdFileVersion {
    #[serde(default = "default_version")]
    pub version: Version,
}

impl SbdFileVersion {
    /// Returns whether this version is compatible with this schema version.
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        #[expect(
            clippy::missing_panics_doc,
            reason = "any valid version is also a valid version requirement"
        )]
        let req = VersionReq::parse(&self.version.to_string()).unwrap();

        req.matches(&schema_version())
    }
}
