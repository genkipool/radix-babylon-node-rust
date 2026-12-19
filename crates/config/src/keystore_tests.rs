use crate::tests::{MINIMAL_FULL, err, ok};
use crate::{ConfigError, Origin, check};

const CREDENTIAL: &str = "keystore_password_credential = \"/etc/radixd/keystore.cred\"\n";

#[test]
fn the_keystore_password_is_either_kept_or_typed_never_both() {
    for java in [
        CREDENTIAL.to_owned(),
        "keystore_password_prompt = true\n".to_owned(),
        format!("{CREDENTIAL}keystore_password_prompt = false\n"),
        "keystore_password_credential = \"\"\nkeystore_password_prompt = true\n".to_owned(),
    ] {
        ok(&format!("{MINIMAL_FULL}[java]\n{java}"));
    }
    let both = format!("{MINIMAL_FULL}[java]\n{CREDENTIAL}keystore_password_prompt = true\n");
    assert_eq!(
        err(&both),
        ConfigError::BadValue {
            key: Some("java.keystore_password_prompt".into()),
            origin: Some(Origin::File)
        }
    );
    let file = format!("{MINIMAL_FULL}[java]\n{CREDENTIAL}");
    let from_env = check(&file, [("RADIXD_JAVA__KEYSTORE_PASSWORD_PROMPT", "true")]).unwrap_err();
    assert_eq!(
        from_env,
        ConfigError::BadValue {
            key: Some("java.keystore_password_prompt".into()),
            origin: Some(Origin::Env)
        }
    );
}
