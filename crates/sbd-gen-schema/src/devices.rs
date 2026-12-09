//! Top-level device definitions.
//!
//! DISCUSSION SKETCH: this module reflects the pattern sketched at
//! <https://pad.riot-os.org/Ariel-OS-sbd-design> -- devices are a flat,
//! top-level list on [`crate::Target`] that reference their bus(es) by
//! alias, rather than being nested under the bus itself (as an earlier
//! iteration of this sketch, and the current `sbd` PR #134, both do).
//! Not yet validated end-to-end; see the sbd#134 follow-up discussion.

#![deny(missing_docs)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A device attached to one or more buses.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    /// The device's type, e.g. a chip name like `wiznet_ethernet_mac_phy_spi`
    /// or `hts221`.
    #[serde(rename = "type")]
    pub type_: String,
    /// User-defined aliases for the device.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Direct SPI wiring: the alias of the [`crate::SpiBus`] this device is
    /// on. Mutually exclusive with `i2c` and `variants` (not enforced at
    /// the type level yet).
    pub spi_bus: Option<String>,
    /// Direct I2C wiring. Mutually exclusive with `spi_bus` and `variants`.
    pub i2c: Option<I2cConnection>,
    /// Alternative wirings, for a device that could be attached via more
    /// than one protocol depending on the board (e.g. SPI or I2C). When
    /// present, `spi_bus`/`i2c` above are unused.
    #[serde(default)]
    pub variants: Vec<DeviceVariant>,
    /// Extra pins beyond the bus connection itself (e.g. `cs`, `reset`,
    /// `int`), applied generically -- the pad's own rationale is "so we
    /// can apply generic handling (e.g. fold these into the `FooNPeripherals`
    /// struct)" -- rather than as named struct fields like the nested
    /// `SpiDevice.drdy` this supersedes.
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    /// Opaque extra data, passed verbatim to the macro.
    #[serde(default)]
    pub config: BTreeMap<String, String>,
    /// For devices that are themselves a bus host (e.g. an I2C
    /// multiplexer): the bus aliases it exposes downstream.
    ///
    /// DISCUSSION SKETCH: schema-only, not yet wired into codegen -- modeling
    /// multiplexers is one of the pad's own open questions.
    #[serde(default)]
    pub downstream_i2c_buses: Vec<String>,
}

/// One alternative wiring for a [`Device`] that supports more than one
/// connection protocol.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceVariant {
    /// SPI wiring for this variant.
    pub spi_bus: Option<String>,
    /// I2C wiring for this variant.
    pub i2c: Option<I2cConnection>,
}

/// A device's I2C wiring: which bus, and its slave address on that bus.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cConnection {
    /// The alias of the [`crate::i2c::I2cBus`] this device is on.
    pub bus: String,
    /// The device's 7-bit I2C slave address, e.g. `"0x5F"`.
    pub address: String,
}
