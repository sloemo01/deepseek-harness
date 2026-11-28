//! Provider-lifetime write-grant materialization.

use super::super::u108a::NativePtr;
use super::super::u108a::win32_abi as abi;
use super::super::u108b::{
    AclError, AclResult, Win32Bindings, grant_write, is_null_ptr, make_well_known_sid,
    revoke_write, throw_last_error,
};

/// One write SID's grant materialization: the parsed SID plus every directory
/// whose DACL/label currently carries its capability edit.
pub struct AclWriteGrant<B: Win32Bindings> {
    /// The write SID in SDDL string form.
    pub write_sid: String,
    api: B,
    sid_ptr: NativePtr,
    low_label_sid_ptr: NativePtr,
    world_sid_ptr: NativePtr,
    revocable_paths: Vec<String>,
    standing_paths: Vec<String>,
}

impl<B: Win32Bindings> AclWriteGrant<B> {
    /// Parse the write SID and create the Low/world SIDs. No ACE is granted by
    /// creation; every failure is fail-closed and releases prior allocations.
    pub fn create(write_sid: impl Into<String>, api: B) -> AclResult<Self> {
        let write_sid = write_sid.into();
        let mut sid_slot = 0;
        if api.convert_string_sid_to_sid_w(&write_sid, &mut sid_slot) == 0 {
            return throw_last_error(&api, "ConvertStringSidToSidW", Some(&write_sid));
        }
        if sid_slot == 0 {
            return throw_last_error(
                &api,
                "ConvertStringSidToSidW",
                Some(&format!("null SID for {write_sid}")),
            );
        }
        let creation = (|| {
            let low_label_sid_ptr = make_well_known_sid(&api, abi::WIN_LOW_LABEL_SID)?;
            let world_result = make_well_known_sid(&api, abi::WIN_WORLD_SID);
            let world_sid_ptr = match world_result {
                Ok(ptr) => ptr,
                Err(error) => {
                    api.local_free(low_label_sid_ptr);
                    return Err(error);
                }
            };
            Ok((low_label_sid_ptr, world_sid_ptr))
        })();
        match creation {
            Ok((low_label_sid_ptr, world_sid_ptr)) => Ok(Self {
                write_sid,
                api,
                sid_ptr: sid_slot,
                low_label_sid_ptr,
                world_sid_ptr,
                revocable_paths: Vec::new(),
                standing_paths: Vec::new(),
            }),
            Err(error) => {
                api.local_free(sid_slot);
                Err(error)
            }
        }
    }

    /// Grant the write ACE, ambient-delete deny, and Low label. The path is
    /// recorded before applying so post-apply failures still receive disposal.
    pub fn add(&mut self, path: impl Into<String>, standing: bool) -> AclResult<()> {
        let path = path.into();
        if standing {
            self.standing_paths.push(path.clone());
        } else {
            self.revocable_paths.push(path.clone());
        }
        grant_write(
            &self.api,
            &path,
            self.sid_ptr,
            self.low_label_sid_ptr,
            self.world_sid_ptr,
        )
    }

    /// Every directory currently carrying the grant, in grant order with
    /// standing entries first (the oracle concatenates the two owner arrays).
    pub fn paths(&self) -> Vec<&str> {
        self.standing_paths
            .iter()
            .chain(&self.revocable_paths)
            .map(String::as_str)
            .collect()
    }

    pub fn standing_paths(&self) -> &[String] {
        &self.standing_paths
    }

    pub fn revocable_paths(&self) -> &[String] {
        &self.revocable_paths
    }

    /// Revoke every revocable grant and free every SID, aggregating every
    /// cleanup failure instead of stopping at the first.
    pub fn dispose(&mut self) -> AclResult<()> {
        let mut failures = Vec::new();
        for path in self.revocable_paths.clone() {
            if let Err(error) = revoke_write(&self.api, path.as_str(), self.sid_ptr) {
                failures.push(error.to_string());
            }
        }
        for (label, sid_ptr) in [
            ("write SID", self.sid_ptr),
            ("Low label SID", self.low_label_sid_ptr),
            ("world SID", self.world_sid_ptr),
        ] {
            let freed = self.api.local_free(sid_ptr);
            if !is_null_ptr(freed) {
                let error = super::super::u108b::throw_last_error_value(
                    &self.api,
                    "LocalFree",
                    Some(label),
                );
                failures.push(error.to_string());
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(AclError::Aggregate {
                message: format!(
                    "AclWriteGrant dispose completed with {} cleanup failure(s)",
                    failures.len()
                ),
                failures,
            })
        }
    }
}
