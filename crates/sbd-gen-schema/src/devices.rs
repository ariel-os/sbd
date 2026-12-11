//! Top-level device definitions.
//!
//! Devices are declared once on [`crate::SbdFile`] (keyed by [`Device::name`],
//! same convention as [`crate::Target`]) and reference their bus(es) by
//! alias, rather than being nested under the bus itself. See
//! [`crate::SbdFile::devices`] for how a device resolves to the target(s)
//! that can see it, including the shared-bus, multi-core case.
//!
//! Nothing in the schema distinguishes which target is bus master vs. a
//! peripheral/listener on a shared bus; assumed irrelevant to SPI
//! (single-master per bus) and unaddressed for I2C multi-master.
//!
//! Open questions:
//! - `variants` resolution picks the first option and warns. Is that an
//!   acceptable default for a protocol-level choice (not just a
//!   same-protocol naming nuance, which is what that convention was built
//!   for elsewhere in this schema)?
//! - I2C multiplexers (`downstream_i2c_buses`) parse but have no codegen
//!   effect yet. Keep as a placeholder, or pull the field until designed?
//! - `pins`/`config` are untyped string maps. Stay fully generic, or give a
//!   few well-known keys (`cs`) real fields?
//! - `variants` and a direct `spi_bus`/`i2c` aren't mutually exclusive at
//!   the type level. Should be rejected at generation time if both are set.

#![deny(missing_docs)]

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A device attached to one or more buses.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    /// This device's unique key in the file-level `devices:` map (same
    /// convention as [`crate::Target::name`]). Must be unique across the
    /// whole fleet, not just this board, since `sbd-gen` merges every
    /// board's file into one `SbdFile` before resolving devices against
    /// targets.
    #[serde(rename = "$key$")]
    pub name: String,
    /// The physical board this device is scoped to -- must equal the
    /// [`crate::Target::board`] of whichever target(s) should see it.
    ///
    /// Required (not inferred) because a device's bus reference (e.g.
    /// `QwiicI2c`) is resolved against bus aliases across the *entire*
    /// fleet once `sbd-gen` merges every board's file together, and
    /// aliases naming a generic connector (`QwiicI2c`, `ArduinoI2c`) are
    /// intentionally reused by unrelated boards. Without this, a device
    /// would silently cross-wire onto any other board that happens to
    /// share the same bus alias.
    pub board: String,
    /// The device's type, e.g. a chip name like `wiznet_ethernet_mac_phy_spi`
    /// or `hts221`.
    #[serde(rename = "type")]
    pub type_: String,
    /// User-defined aliases for the device.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Direct SPI wiring: the alias of the [`crate::SpiBus`] this device is
    /// on. Mutually exclusive with `i2c` and `variants` in practice, but
    /// not enforced yet (see the module docs).
    pub spi_bus: Option<String>,
    /// Direct I2C wiring. Mutually exclusive with `spi_bus` and `variants`
    /// in practice, but not enforced yet (see the module docs).
    pub i2c: Option<I2cConnection>,
    /// Alternative wirings, for a device that could be attached via more
    /// than one protocol depending on the board (e.g. SPI or I2C). When
    /// present, `spi_bus`/`i2c` above are unused.
    ///
    /// Codegen currently picks the first variant that resolves and warns on
    /// more than one; see the module docs for the open question on whether
    /// that's right for a protocol-level choice. This and `spi_bus`/`i2c`
    /// above also aren't currently validated as mutually exclusive.
    #[serde(default)]
    pub variants: Vec<DeviceVariant>,
    /// Extra pins beyond the bus connection itself (e.g. `cs`, `reset`,
    /// `int`), applied generically so they can be folded into the
    /// generated `FooNPeripherals` struct, rather than as named struct
    /// fields like the nested `SpiDevice.drdy` this supersedes.
    ///
    /// Fully generic, untyped string maps for now; see the module docs for
    /// the open question on whether a few well-known keys (e.g. `cs`)
    /// should instead be real, typed fields.
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    /// Opaque extra data, passed verbatim to the macro.
    ///
    /// Same open question as `pins` above (see the module docs).
    #[serde(default)]
    pub config: BTreeMap<String, String>,
    /// For devices that are themselves a bus host (e.g. an I2C
    /// multiplexer): the bus aliases it exposes downstream.
    ///
    /// Parses but has no codegen effect yet; see the module docs for the
    /// open question on whether that's an acceptable placeholder or
    /// whether the field should be pulled until a real design exists.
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
