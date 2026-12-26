//! The request types of the `/extensions` routes.

use super::*;

const ROLE_REQUIREMENT: Class = Class {
    name: "EntitiesByRoleRequirementRequestRequirement",
    creator: false,
    fields: &[
        required("resource_address", STR),
        field("non_fungible_id", STR),
    ],
};

request!(
    /// `/extensions/entities-by-role-requirement/page`
    /// (`EntitiesByRoleRequirementPageRequestValidator`, which checks neither the cursor nor the
    /// page's size).
    EntitiesByRoleRequirementPageRequest,
    &[
        CURSOR,
        LIMIT,
        required("resource_address", STR),
        field("non_fungible_id", STR),
    ],
    |r, cx, f| {
        f.address(r, RESOURCE, cx);
    }
);

request!(
    /// `/extensions/entities-by-role-requirement/lookup`
    /// (`EntitiesByRoleRequirementLookupRequestValidator`).
    EntitiesByRoleRequirementLookupRequest,
    &[required(
        "requirements",
        Ty::List(&Ty::Obj(&ROLE_REQUIREMENT))
    )],
    |r, cx, f| {
        f.list(
            r,
            ("requirements", "Requirements", "Requirements"),
            MAX_ROLE_REQUIREMENTS,
            |f, path, item| f.requirement(path, item, cx),
        );
    }
);

/// The Gateway's `NonFungibleGlobalId`: both must be there, null or not.
const GLOBAL_ID: Class = Class {
    name: "NonFungibleGlobalId",
    creator: false,
    fields: &[
        required("resource_address", STR),
        required("non_fungible_id", STR),
    ],
};

request!(
    /// `/extensions/implicit-requirements/lookup` (`ImplicitRequirementsLookupRequestValidator`).
    ImplicitRequirementsLookupRequest,
    &[required("requirements", Ty::List(&Ty::Obj(&GLOBAL_ID)))],
    |r, cx, f| {
        f.list(
            r,
            ("requirements", "Requirements", "Requirements"),
            MAX_PAGE_SIZE,
            |f, path, item| f.implicit_requirement(path, item, cx),
        );
    }
);

request!(
    /// `/extensions/resource-holders/page` (`ResourceHoldersRequestValidator`).
    ResourceHoldersRequest,
    &[CURSOR, LIMIT, field("resource_address", STR)],
    |r, cx, f| {
        let (json, path, words) = RESOURCE;
        f.not_null(r, json, path, words);
        f.address_only(r, json, path, cx);
        f.cursor(r);
        f.limit(r);
    }
);
