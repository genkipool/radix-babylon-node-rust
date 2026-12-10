#![allow(clippy::unwrap_used, reason = "test")]

use radix_common::prelude::*;
use radix_engine_interface::blueprints::package::{
    AuthConfig, FunctionAuth, MethodAuthTemplate, RoleSpecification, StaticRoleDefinition,
};
use radix_engine_interface::blueprints::resource::{
    AccessRule, MethodAccessibility, RoleKey, RoleList,
};
use radix_engine_interface::prelude::{MethodKey, PackageRoyaltyConfig};
use serde_json::json;

use super::{auth_config_json, royalty_config_json};

#[test]
fn royalty_configs_are_the_gateway_s_model_without_nulls() {
    assert_eq!(
        royalty_config_json(&PackageRoyaltyConfig::Disabled),
        json!({"is_enabled": false})
    );
    let rules = indexmap!(
        "free".to_owned() => RoyaltyAmount::Free,
        "xrd".to_owned() => RoyaltyAmount::Xrd(Decimal::from_str("0.5").unwrap()),
        "usd".to_owned() => RoyaltyAmount::Usd(Decimal::from(2)),
    );
    assert_eq!(
        royalty_config_json(&PackageRoyaltyConfig::Enabled(rules)),
        json!({"is_enabled": true, "method_rules": [
            {"method_name": "free"},
            {"method_name": "xrd", "royalty_amount": {"amount": "0.5", "unit": "XRD"}},
            {"method_name": "usd", "royalty_amount": {"amount": "2", "unit": "USD"}},
        ]})
    );
}

#[test]
fn auth_configs_keep_every_field_null_ones_too() {
    let enc = AddressBech32Encoder::new(&NetworkDefinition::mainnet());
    let root_only = AuthConfig {
        function_auth: FunctionAuth::RootOnly,
        method_auth: MethodAuthTemplate::StaticRoleDefinition(StaticRoleDefinition {
            roles: RoleSpecification::UseOuter,
            methods: indexmap!(
                MethodKey::new("inner") => MethodAccessibility::OuterObjectOnly,
            ),
        }),
    };
    assert_eq!(
        auth_config_json(&enc, &root_only).unwrap(),
        json!({
            "function_auth_type": "RootOnly",
            "function_access_rules": null,
            "method_auth_type": "StaticRoleDefinition",
            "method_roles": {
                "role_specification": "UseOuter",
                "roles": null,
                "method_accessibility_map": {"inner": {"type": "OuterObjectOnly"}},
            },
        })
    );
    let rules = AuthConfig {
        function_auth: FunctionAuth::AccessRules(indexmap!(
            "new".to_owned() => AccessRule::AllowAll,
            "burn".to_owned() => AccessRule::DenyAll,
        )),
        method_auth: MethodAuthTemplate::StaticRoleDefinition(StaticRoleDefinition {
            roles: RoleSpecification::Normal(indexmap!(
                RoleKey::new("admin") => RoleList { list: vec![RoleKey::new("super")] },
            )),
            methods: indexmap!(
                MethodKey::new("set") => MethodAccessibility::RoleProtected(
                    RoleList { list: vec![RoleKey::new("admin")] },
                ),
                MethodKey::new("get") => MethodAccessibility::Public,
                MethodKey::new("own") => MethodAccessibility::OwnPackageOnly,
            ),
        }),
    };
    assert_eq!(
        auth_config_json(&enc, &rules).unwrap(),
        json!({
            "function_auth_type": "FunctionAccessRules",
            "function_access_rules": {"new": {"type": "AllowAll"}, "burn": {"type": "DenyAll"}},
            "method_auth_type": "StaticRoleDefinition",
            "method_roles": {
                "role_specification": "Normal",
                "roles": {"admin": {"updater_roles": ["super"]}},
                "method_accessibility_map": {
                    "set": {"type": "RoleProtected", "allowed_roles": ["admin"]},
                    "get": {"type": "Public"},
                    "own": {"type": "OwnPackageOnly"},
                },
            },
        })
    );
    let allow_all = AuthConfig {
        function_auth: FunctionAuth::AllowAll,
        method_auth: MethodAuthTemplate::AllowAll,
    };
    assert_eq!(
        auth_config_json(&enc, &allow_all).unwrap(),
        json!({
            "function_auth_type": "AllowAll",
            "function_access_rules": null,
            "method_auth_type": "AllowAll",
            "method_roles": null,
        })
    );
}
