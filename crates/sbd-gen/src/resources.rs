use anyhow::{Result, anyhow};
use std::collections::HashMap;

use sbd_gen_schema::Target;

pub struct Resources {
    // Key names a resource, value is informational "claimed by".
    claims: HashMap<String, String>,
}

impl Resources {
    // (not using `_target` yet, keeping for future evolution)
    pub fn new(_target: &Target) -> Self {
        Resources {
            claims: HashMap::new(),
        }
    }

    /// Claim a resource.
    ///
    /// This function is used to mark a resource, represented as a string. `by` is informational.
    ///
    /// The key is owned (not borrowed) rather than tied to the lifetime of
    /// whatever the resource name came from -- e.g. a device's `pins` map,
    /// which (unlike bus/LED/button fields) isn't itself part of the
    /// borrowed `Target` this resource tracker is otherwise built from.
    pub fn claim<T: AsRef<str>, U: AsRef<str>>(&mut self, resource: T, by: U) -> Result<()> {
        let resource = resource.as_ref();
        let by = by.as_ref();

        if let Some(other) = self.claims.get(resource) {
            Err(anyhow!(
                "`{by}` wants to claim `{resource}` but that is already used by `{other}`"
            ))
        } else {
            self.claims.insert(resource.to_string(), by.to_string());
            Ok(())
        }
    }
}
