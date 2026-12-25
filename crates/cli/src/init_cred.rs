//! The keystore password `init` makes: random, never on a command line or shown, kept where only
//! systemd reads it, and sealed to the TPM2 when the node type allows (see [`Tpm2`]).

use crate::host::Host;
use crate::init_files::InitSpec;
use crate::launch::KEYSTORE_PASSWORD_CREDENTIAL;
use crate::outcome::Refusal;
use crate::steps::{run_step, step_failed};

/// Random bytes of a new keystore password.
const PASSWORD_BYTES: usize = 32;

/// How the keystore password is sealed besides the machine's credential key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tpm2 {
    /// Asked for with `--tpm2`: no TPM2 is an error.
    Required,
    /// A full node: a lost TPM only means making a new key, so it is used when it works.
    IfPresent,
    /// A validator not asked: a lost or cleared TPM would lose its key for good.
    Never,
}

/// A new keystore password, kept where only systemd reads it: encrypted with `systemd-creds`
/// (systemd 250 and later), else a root-only plain file for `LoadCredential` (older systemd, such
/// as Ubuntu 22.04's 249). Never on a command line. Returns the credential's path and whether it
/// is sealed to the TPM2 too. The key is named, never `auto`: `auto` leaves a TPM2 out when the
/// firmware does not report it (seen with a `SeaBIOS` virtual machine), so the outcome would
/// depend on the machine.
pub(crate) fn keystore_credential(
    spec: &InitSpec,
    tpm2: Tpm2,
    host: &dyn Host,
) -> Result<(String, bool), Refusal> {
    let no_tpm2 = || Refusal::new("init-no-tpm2", "command", "systemd-creds".to_owned());
    let password = host
        .random_hex(PASSWORD_BYTES)
        .ok_or_else(|| Refusal::new("init-no-random", "path", "/dev/urandom".to_owned()))?;
    if host.command("systemd-creds", &["--version"]).is_none() {
        if tpm2 == Tpm2::Required {
            return Err(no_tpm2());
        }
        let plain = spec.file(KEYSTORE_PASSWORD_CREDENTIAL);
        host.create_new(&plain, &password)
            .map_err(|e| Refusal::new(e.message_id(), "path", plain.clone()))?;
        return Ok((plain, false));
    }
    let cred = spec.file(&format!("{KEYSTORE_PASSWORD_CREDENTIAL}.cred"));
    let name = format!("--name={KEYSTORE_PASSWORD_CREDENTIAL}");
    let encrypt = |key: &str| {
        let args = ["encrypt", key, name.as_str(), "-", cred.as_str()];
        host.command_input("systemd-creds", &args, &password)
            .ok_or_else(|| step_failed("systemd-creds", &args))
    };
    let sealed = tpm2 != Tpm2::Never && encrypt("--with-key=host+tpm2").is_ok();
    if !sealed {
        if tpm2 == Tpm2::Required {
            return Err(no_tpm2());
        }
        run_step(host, "rm", &["-f", &cred])?;
        encrypt("--with-key=host")?;
    }
    run_step(host, "chmod", &["0600", &cred])?;
    Ok((cred, sealed))
}
