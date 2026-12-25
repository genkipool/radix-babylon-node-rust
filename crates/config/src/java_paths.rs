//! The `[java]` paths as the code reads them.

use crate::model::JavaSection;

/// The `[java]` paths as the code uses them: an empty path means unset, as if the key were left
/// out, so every command reads one answer.
impl JavaSection {
    /// The node's `.config` file.
    #[must_use]
    pub fn config_file(&self) -> Option<&str> {
        chosen(self.config_file.as_ref())
    }

    /// The environment file.
    #[must_use]
    pub fn environment_file(&self) -> Option<&str> {
        chosen(self.environment_file.as_ref())
    }

    /// The node distribution directory.
    #[must_use]
    pub fn dist_dir(&self) -> Option<&str> {
        chosen(self.dist_dir.as_ref())
    }

    /// The node's working directory.
    #[must_use]
    pub fn working_dir(&self) -> Option<&str> {
        chosen(self.working_dir.as_ref())
    }

    /// The JVM class data archive.
    #[must_use]
    pub fn class_data_archive(&self) -> Option<&str> {
        chosen(self.class_data_archive.as_ref())
    }

    /// The name of the systemd credential that holds the keystore password.
    #[must_use]
    pub fn keystore_password_credential(&self) -> Option<&str> {
        chosen(self.keystore_password_credential.as_ref())
    }
}

fn chosen(path: Option<&String>) -> Option<&str> {
    path.map(String::as_str).filter(|p| !p.is_empty())
}
