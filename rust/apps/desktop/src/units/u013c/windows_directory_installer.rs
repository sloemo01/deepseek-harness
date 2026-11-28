//! Text adapters for the pinned electron-builder NSIS templates.

use dsh_prelude::anyhow::{Result, anyhow, bail};

pub fn replace_once(source: &str, before: &str, after: &str) -> Result<String> {
    if source.matches(before).count() != 1 {
        bail!("Desktop NSIS template changed: {before}");
    }
    Ok(source.replacen(before, after, 1))
}

/// Preserve upstream registration and uninstall UI while replacing payload installation.
pub fn directory_install_section(source: &str) -> Result<String> {
    let mut result = source.replace("\r\n", "\n");
    result = replace_once(
        &result,
        "!include installer.nsh",
        r#"!include installer.nsh
!macroundef extractUsing7za
!macro extractUsing7za FILE
  !insertmacro dshExtractPayload "${FILE}"
!macroend
!macroundef uninstallOldVersion
!macro uninstallOldVersion ROOT_KEY
  !insertmacro readReg $R4 "${ROOT_KEY}" "${INSTALL_REGISTRY_KEY}" InstallLocation
  ${If} $R4 == $INSTDIR
    StrCpy $R0 0
    ClearErrors
  ${Else}
    Push "${ROOT_KEY}"
    Call uninstallOldVersion
  ${EndIf}
!macroend"#,
    )?;
    result = replace_once(
        &result,
        "!insertmacro setLinkVars",
        "!insertmacro setLinkVars\n!insertmacro dshStageApplication",
    )?;
    result = replace_once(
        &result,
        "!insertmacro installApplicationFiles",
        "Call dshPromoteDirectories\nIfErrors 0 +3\n  SetErrorLevel 2\n  Quit",
    )?;
    result = replace_once(
        &result,
        "!ifdef UNINSTALLER_ICON\n  File /oname=uninstallerIcon.ico \"${UNINSTALLER_ICON}\"\n!endif\n",
        "",
    )?;
    Ok(result)
}

/// Clean staged directories on upstream Quit paths, including silent installers.
pub fn directory_installer_exits(source: &str) -> String {
    let mut output = String::with_capacity(source.len() + source.len() / 4);
    for line in source.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let indent_len = content.len() - content.trim_start().len();
        if content.trim() == "Quit" {
            let indent = &content[..indent_len];
            output.push_str(indent);
            output.push_str("!ifndef BUILD_UNINSTALLER\n");
            output.push_str(indent);
            output.push_str("Call dshCleanupDirectories\n");
            output.push_str(indent);
            output.push_str("!endif\n");
        }
        output.push_str(line);
    }
    output
}

/// Reserve `--updated` for replacement at the same path while retaining data during relocation.
pub fn directory_install_util(source: &str) -> Result<String> {
    replace_once(
        &source.replace("\r\n", "\n"),
        "    # always pass --updated flag - to ensure that if DELETE_APP_DATA_ON_UNINSTALL is defined, user data will be not removed\n    StrCpy $0 \"$0 --updated\"",
        "    # /KEEP_APP_DATA retains data during relocation; old path registrations must be removed.\n    ${if} $installationDir == $INSTDIR\n      StrCpy $0 \"$0 --updated\"\n    ${endif}",
    )
}

fn remove_range(source: &str, start_marker: &str, end_marker: &str, error: &str) -> Result<String> {
    let start = source
        .find(start_marker)
        .ok_or_else(|| anyhow!(error.to_owned()))?;
    let end = source[start..]
        .find(end_marker)
        .map(|index| start + index)
        .ok_or_else(|| anyhow!(error.to_owned()))?;
    Ok(format!("{}{}", &source[..start], &source[end..]))
}

fn uninstall_note_operation(line: &str) -> Option<String> {
    let indent_len = line.len() - line.trim_start().len();
    let indent = &line[..indent_len];
    let operation = line.trim();
    let matched = operation.starts_with("DeleteRegKey SHELL_CONTEXT \"")
        || (operation.starts_with("Delete \"$old")
            && (operation.ends_with("DesktopLink\"") || operation.ends_with("StartMenuLink\"")));
    if !matched {
        return None;
    }
    let cleaned = operation.replace('"', "");
    Some(format!(
        "{indent}ClearErrors\n{indent}{operation}\n{indent}${{If}} ${{Errors}}\n{indent}  ${{IfNot}} ${{isUpdated}}\n{indent}    System::Call '$PLUGINSDIR\\window-frame.dll::UninstallNote(p $UnSession, w \"[unverified] {cleaned}\") ?c'\n{indent}  ${{EndIf}}\n{indent}${{EndIf}}"
    ))
}

/// Retain original uninstall directory and bypass shared cleanup for directory-only removal.
pub fn directory_uninstaller(source: &str) -> Result<String> {
    let mut normalized = source.replace("\r\n", "\n");
    normalized = normalized
        .replace("\"$INSTDIR$R0", "\"\\\\?\\$INSTDIR$R0")
        .replace(
            "\"$PLUGINSDIR\\old-install",
            "\"\\\\?\\$PLUGINSDIR\\old-install",
        );
    normalized = replace_once(
        &normalized,
        "Function un.onInit\n",
        "Var dshUninstallDirectory\nFunction un.onInit\n  StrCpy $dshUninstallDirectory $INSTDIR\n",
    )?;
    normalized = replace_once(
        &normalized,
        "  !insertmacro initMultiUser",
        r#"  !insertmacro initMultiUser
  StrCpy $INSTDIR $dshUninstallDirectory
  ${If} ${isUpdated}
    ReadRegStr $R0 SHELL_CONTEXT "${INSTALL_REGISTRY_KEY}" InstallLocation
    GetFullPathName $R0 "$R0\."
    GetFullPathName $R1 "$INSTDIR\."
    ${If} $R0 != $R1
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}"#,
    )?;
    let payload_start = normalized
        .find("  # delete the installed files\n")
        .ok_or_else(|| anyhow!("NSIS uninstaller payload template changed"))?;
    let payload_end = normalized[payload_start..]
        .find("  ${ifNot} ${isKeepShortcuts}")
        .map(|index| payload_start + index)
        .ok_or_else(|| anyhow!("NSIS uninstaller payload template changed"))?;
    normalized = format!(
        "{}  ${{If}} ${{isUpdated}}\n{}  ${{EndIf}}\n  ${{If}} $UnDirectoryOnly == 1\n    Goto dshUninstallFinished\n  ${{EndIf}}\n{}",
        &normalized[..payload_start],
        &normalized[payload_start..payload_end],
        &normalized[payload_end..]
    );
    normalized = replace_once(
        &normalized,
        "  !ifdef ONE_CLICK\n    !insertmacro quitSuccess",
        "dshUninstallFinished:\n  Call un.FinishCleanup\n  !ifdef ONE_CLICK\n    !insertmacro quitSuccess",
    )?;
    normalized = remove_range(
        &normalized,
        "  Var /GLOBAL isDeleteAppData\n",
        "  DeleteRegKey SHELL_CONTEXT \"${UNINSTALLER_REGISTRY_KEY}\"",
        "NSIS uninstaller data removal template changed",
    )
    .or_else(|_| {
        remove_range(
            &normalized,
            "  Var /GLOBAL isDeleteAppData\n",
            "  DeleteRegKey SHELL_CONTEXT \"${UNINSTALL_REGISTRY_KEY}\"",
            "NSIS uninstaller data removal template changed",
        )
    })?;
    let mut annotated = String::with_capacity(normalized.len());
    for line in normalized.split_inclusive('\n') {
        let newline = line.ends_with('\n');
        let content = line.strip_suffix('\n').unwrap_or(line);
        if let Some(replacement) = uninstall_note_operation(content) {
            annotated.push_str(&replacement);
            if newline {
                annotated.push('\n');
            }
        } else {
            annotated.push_str(line);
        }
    }
    replace_once(
        &annotated,
        "RMDir /r $INSTDIR",
        "RMDir /r \"\\\\?\\$INSTDIR\"",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_every_quit_with_staging_cleanup() {
        let adapted = directory_installer_exits("  Quit\nQuit\n");
        assert_eq!(adapted.matches("Call dshCleanupDirectories").count(), 2);
        assert!(adapted.contains("!ifndef BUILD_UNINSTALLER"));
    }

    #[test]
    fn rejects_changed_install_util_template() {
        let source = "before\n    # always pass --updated flag - to ensure that if DELETE_APP_DATA_ON_UNINSTALL is defined, user data will be not removed\n    StrCpy $0 \"$0 --updated\"\nafter\n";
        let adapted = directory_install_util(source).unwrap();
        assert!(adapted.contains("${if} $installationDir == $INSTDIR"));
        assert!(directory_install_util("changed").is_err());
    }
}
