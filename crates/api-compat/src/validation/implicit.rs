//! The rule of `/extensions/implicit-requirements/lookup`'s resources.

use bech32::ToBase32;
use radix_common::prelude::{
    ED25519_SIGNATURE_RESOURCE, GLOBAL_CALLER_RESOURCE, PACKAGE_OF_DIRECT_CALLER_RESOURCE,
    SECP256K1_SIGNATURE_RESOURCE, SYSTEM_EXECUTION_RESOURCE,
};
use serde_json::Value;

use super::{Context, Failures};

/// The badges the engine gives by itself, in the order the Gateway names them.
const IMPLICIT_RESOURCES: [radix_common::prelude::ResourceAddress; 5] = [
    ED25519_SIGNATURE_RESOURCE,
    SECP256K1_SIGNATURE_RESOURCE,
    GLOBAL_CALLER_RESOURCE,
    PACKAGE_OF_DIRECT_CALLER_RESOURCE,
    SYSTEM_EXECUTION_RESOURCE,
];

impl Failures {
    /// One `requirements` item: `NotEmpty`, then `ImplicitRequirementNonFungibleGlobalIdValidator`
    /// (`NotEmpty`, a `RadixAddressValidator` and one of the engine's badges, by its exact text).
    pub(crate) fn implicit_requirement(&mut self, path: &str, value: &Value, cx: &Context<'_>) {
        self.requirement(path, value, cx);
        if value.is_null() {
            return;
        }
        let hrp = format!("resource_{}", cx.hrp_suffix);
        let allowed: Vec<_> = IMPLICIT_RESOURCES
            .iter()
            .filter_map(|resource| {
                let data = resource.as_bytes().to_base32();
                bech32::encode(&hrp, data, bech32::Variant::Bech32m).ok()
            })
            .collect();
        let asked = value.get("resource_address").and_then(Value::as_str);
        if !asked.is_some_and(|asked| allowed.iter().any(|address| address == asked)) {
            let allowed = allowed.join(", ");
            self.add(
                &format!("{path}.ResourceAddress"),
                format!("Only implicit requirement resource addresses are allowed: {allowed}"),
            );
        }
    }
}
