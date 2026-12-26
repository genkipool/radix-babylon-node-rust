//! The request types about validators.

use super::*;

request!(
    /// `/state/validators/list` (`StateValidatorsListRequestValidator`).
    StateValidatorsListRequest,
    &[AT, CURSOR],
    |r, cx, f| {
        f.ledger_state(r, cx);
        f.cursor(r);
        f.paginable(r);
    }
);

request!(
    /// `/statistics/validators/uptime` (`ValidatorsUptimeRequestValidator`).
    ValidatorsUptimeRequest,
    &[
        AT,
        field("from_ledger_state", Ty::Obj(&LEDGER_STATE)),
        required("validator_addresses", STRINGS),
    ],
    |r, cx, f| {
        f.ledger_state(r, cx);
        f.selector(r.get("from_ledger_state"), "FromLedgerState", cx);
        f.list(
            r,
            (
                "validator_addresses",
                "ValidatorAddresses",
                "Validator Addresses",
            ),
            MAX_UPTIME_VALIDATORS,
            |f, path, address| f.address_item((path, "Validator Addresses"), address, cx),
        );
    }
);
