//! I2C related structs of the SBD schema.

#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

/// Represents the MCU side of I2C Bus.
///
/// Devices on this bus are not nested here -- see [`crate::devices::Device`],
/// which references a bus by its `aliases` entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cBus {
    /// Serial Clock Line pin.
    pub scl_pin: String,
    /// Serial Data Line pin.
    pub sda_pin: String,
    /// User-defined aliases for the bus.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// List of possible MCU I2C controller peripherals usable for this bus.
    #[serde(default)]
    pub possible_peripherals: Vec<String>,
}
