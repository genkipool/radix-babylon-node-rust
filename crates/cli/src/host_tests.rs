use super::*;

#[test]
fn each_system_error_names_what_the_operator_can_act_on() {
    use std::io::ErrorKind as K;
    assert_eq!(ReadError::from(K::NotFound), ReadError::NotFound);
    assert_eq!(
        ReadError::from(K::PermissionDenied),
        ReadError::PermissionDenied
    );
    assert_eq!(ReadError::from(K::InvalidData), ReadError::NotText);
    assert_eq!(ReadError::from(K::Interrupted), ReadError::Other);
    assert_eq!(
        WriteError::from(K::PermissionDenied),
        WriteError::PermissionDenied
    );
    assert_eq!(WriteError::from(K::InvalidInput), WriteError::Redirected);
    assert_eq!(WriteError::from(K::InvalidData), WriteError::Changed);
    assert_eq!(WriteError::from(K::StorageFull), WriteError::Other);
    assert_eq!(
        AskError::from(K::PermissionDenied),
        AskError::PermissionDenied
    );
    assert_eq!(AskError::from(K::NotFound), AskError::NotRunning);
    assert_eq!(CreateError::from(K::AlreadyExists), CreateError::Exists);
    assert_eq!(
        CreateError::from(K::PermissionDenied),
        CreateError::Write(WriteError::PermissionDenied)
    );
    assert_eq!(
        CreateError::from(K::StorageFull),
        CreateError::Write(WriteError::Other)
    );
}
