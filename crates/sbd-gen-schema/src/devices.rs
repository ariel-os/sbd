//! Top-level device definitions.
//!
//! This module reflects the pattern sketched at
//! <https://pad.riot-os.org/Ariel-OS-sbd-design> -- devices are a flat,
//! top-level list on [`crate::Target`] that reference their bus(es) by
//! alias, rather than being nested under the bus itself.
//!
//! DECISIONS NEEDED before this is final (see the PR's Open Questions for
//! full writeups):
//! 1. `variants` resolution picks the first option and warns -- is that
//!    an acceptable default for a *protocol*-level choice (not just a
//!    same-protocol naming nuance, which is what that convention was
//!    built for elsewhere in this schema)?
//! 2. Devices visible from more than one target (shared-bus multi-core
//!    boards) -- unaddressed, not attempted here.
//! 3. I2C multiplexers (`downstream_i2c_buses`) -- parses, no codegen
//!    effect. Keep as a placeholder, or pull the field until designed?
//! 5. `pins`/`config` are untyped string maps -- stay fully generic, or
//!    give a few well-known keys (`cs`) real fields?
//! 6. `variants` and direct `spi_bus`/`i2c` aren't mutually exclusive at
//!    the type level -- should be rejected at generation time if both
//!    are set, regardless of how 1 is resolved.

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
    /// on. See decision 6 in the module docs: mutually exclusive with `i2c`
    /// and `variants` in practice, but not enforced yet.
    pub spi_bus: Option<String>,
    /// Direct I2C wiring. See decision 6 in the module docs: mutually
    /// exclusive with `spi_bus` and `variants` in practice, but not
    /// enforced yet.
    pub i2c: Option<I2cConnection>,
    /// Alternative wirings, for a device that could be attached via more
    /// than one protocol depending on the board (e.g. SPI or I2C). When
    /// present, `spi_bus`/`i2c` above are unused.
    ///
    /// See decision 1 in the module docs: codegen currently picks the
    /// first variant that resolves and warns on more than one -- an open
    /// question whether that's right for a protocol-level choice. See
    /// also decision 6: this and `spi_bus`/`i2c` above aren't currently
    /// validated as mutually exclusive.
    #[serde(default)]
    pub variants: Vec<DeviceVariant>,
    /// Extra pins beyond the bus connection itself (e.g. `cs`, `reset`,
    /// `int`), applied generically -- the pad's own rationale is "so we
    /// can apply generic handling (e.g. fold these into the `FooNPeripherals`
    /// struct)" -- rather than as named struct fields like the nested
    /// `SpiDevice.drdy` this supersedes.
    ///
    /// See decision 5 in the module docs: these are fully generic, untyped
    /// string maps -- open question whether a few well-known keys (e.g.
    /// `cs`) should instead be real, typed fields.
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    /// Opaque extra data, passed verbatim to the macro.
    ///
    /// See decision 5 in the module docs, same question as `pins` above.
    #[serde(default)]
    pub config: BTreeMap<String, String>,
    /// For devices that are themselves a bus host (e.g. an I2C
    /// multiplexer): the bus aliases it exposes downstream.
    ///
    /// Decision 3 in the module docs: this parses but has no codegen
    /// effect yet. Open question whether that's an acceptable placeholder
    /// or whether the field should be pulled until a real design exists.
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
