// Message values from packages/client/ui-plugin-manager/src/client/locales.ts.
pub(super) const MESSAGES: &[(&str, &str)] = &[
    ("addPlugin", r#"Plugin hinzufügen"#),
    ("applyingChange", r#"Anwenden von Änderungen auf {name}"#),
    ("backToList", r#"Zurück zu Plugins"#),
    ("backToPackage", r#"Zurück zu {name}"#),
    ("basicTitle", r#"Integrierte Plugin-Einstellungen"#),
    ("bundlesTitle", r#"Installierte Plugins"#),
    ("cancel", r#"Abbrechen"#),
    (
        "chooseAddMethod",
        r#"Wählen Sie aus, wie Sie ein Plugin hinzufügen möchten"#,
    ),
    (
        "clientSyncFailed",
        r#"Einige Plugins konnten auf dieser Seite nicht synchronisiert werden. Die Host-Aktivierung bleibt unverändert."#,
    ),
    (
        "clientSyncRetry",
        r#"Versuchen Sie es erneut mit dieser Seite"#,
    ),
    (
        "clientSyncing",
        r#"Plugins auf dieser Seite werden synchronisiert…"#,
    ),
    ("close", r#"Schließen"#),
    ("configureRow", r#"Konfigurieren Sie {name}"#),
    ("confirmUninstall", r#"Deinstallieren"#),
    (
        "confirmUninstallDescription",
        r#"Was es bietet, verschwindet, sobald es deinstalliert wird."#,
    ),
    ("confirmUninstallTitle", r#"„{name}“ deinstallieren?"#),
    ("crumbRoot", r#"Plugins"#),
    (
        "detailFailed",
        r#"Die Details konnten nicht gelesen werden."#,
    ),
    ("detailFootnotes", r#"Fußnoten"#),
    (
        "detailInvalid",
        r#"Das Plugin deklariert eine ungültige Detaildatei."#,
    ),
    ("detailLoading", r#"Details lesen"#),
    (
        "detailNetwork",
        r#"Die Quelle der Details konnte nicht erreicht werden."#,
    ),
    ("detailTitle", r#"Details"#),
    (
        "detailTooLarge",
        r#"Die Details überschreiten die Größenbeschränkung und wurden nicht geladen."#,
    ),
    ("empty", r#"Es sind noch keine Plugins installiert."#),
    ("enableToggle", r#"Aktivieren Sie {name}"#),
    (
        "error",
        r#"Es konnten nicht alle Plugins gelesen werden, möglicherweise aufgrund eines Netzwerkproblems"#,
    ),
    ("extensionsTitle", r#"Experimentelle Plugins"#),
    (
        "failedDisable",
        r#"Konnte nicht deaktiviert werden: {reason}"#,
    ),
    ("failedEnable", r#"Konnte nicht aktiviert werden: {reason}"#),
    (
        "failedRowDisable",
        r#"Die Komponente {reason} konnte nicht deaktiviert werden"#,
    ),
    (
        "failedRowEnable",
        r#"Die Komponente {reason} konnte nicht aktiviert werden"#,
    ),
    (
        "failedUninstall",
        r#"Konnte nicht deinstalliert werden: {reason}"#,
    ),
    (
        "infoDescription",
        r#"Konfigurieren Sie hier offizielle Plugins und installieren, verwalten und konfigurieren Sie andere Plugins."#,
    ),
    ("infoLabel", r#"Über Plugins"#),
    (
        "installApplying",
        r#"Konfiguration wird angewendet, bitte warten…"#,
    ),
    (
        "installApplyingCancellationError",
        r#"Die Stornierung wurde nicht bestätigt. Installation wird angewendet; warte auf das Ergebnis. {reason}"#,
    ),
    (
        "installApprovalCaution",
        r#"Lassen Sie nur Pakete zu, denen Sie vertrauen."#,
    ),
    (
        "installApprovalConsequence",
        r#"Sobald sie zugelassen sind, werden die Skripte hier mit Ihren Berechtigungen ausgeführt und die Berechtigung wird in diesem Profil gespeichert."#,
    ),
    (
        "installApprovalDescription",
        r#"Diese Pakete verfügen über Installationsskripte, die pnpm nicht ausgeführt hat."#,
    ),
    (
        "installApprovalTitle",
        r#"Installationsskripte benötigen eine Genehmigung"#,
    ),
    (
        "installApproveAndRetry",
        r#"Lassen Sie diese Skripte zu und versuchen Sie es erneut"#,
    ),
    (
        "installAttempt",
        r#"{previous} konnte das Paket nicht bereitstellen; erneuter Versuch über {registry} (Registrierung {index} von {total})"#,
    ),
    (
        "installAttemptBadge",
        r#"Versuchen Sie {index} · {registry}"#,
    ),
    (
        "installAwaitingAcceptance",
        r#"Warten darauf, dass der Host die Installation akzeptiert. Die Stornierung wird nach der Bestätigung automatisch wiederholt."#,
    ),
    (
        "installBackgroundApplying",
        r#"Die Installation wird ausgeführt und kann nicht abgebrochen werden. Installationsfortschritt anzeigen."#,
    ),
    (
        "installBackgroundDone",
        r#"Installation abgeschlossen. Installationsdetails anzeigen."#,
    ),
    (
        "installBackgroundFailed",
        r#"Die Installation ist fehlgeschlagen. Installationsdetails anzeigen."#,
    ),
    (
        "installBackgroundUnconfirmed",
        r#"Der Installationsstatus ist unbestätigt. Weitere Informationen finden Sie in der Installation."#,
    ),
    (
        "installBackgroundUnknown",
        r#"Installationsergebnis nicht verfügbar. Überprüfen Sie die Plugin-Liste."#,
    ),
    (
        "installBundledDescription",
        r#"Aktivieren Sie es, ohne eine weitere Kopie herunterzuladen"#,
    ),
    (
        "installBundledTitle",
        r#"Dieses Plugin wird mit DSH geliefert"#,
    ),
    ("installCancel", r#"Installation abbrechen"#),
    (
        "installCancelAndEdit",
        r#"Brechen Sie die Installation ab und kehren Sie zur Bearbeitung zurück"#,
    ),
    (
        "installCancelUnconfirmed",
        r#"Die Installation wurde nicht bestätigt und gestoppt. Versuchen Sie den Abbruch erneut oder warten Sie auf das Installationsergebnis. {reason}"#,
    ),
    (
        "installCancelled",
        r#"Installation abgebrochen; Das Plugin ist nicht aktiviert und heruntergeladene Dateien bleiben möglicherweise bestehen"#,
    ),
    ("installCancelledShort", r#"Abgesagt"#),
    ("installCancelling", r#"Installation wird gestoppt…"#),
    ("installChangeRegistry", r#"Registrierung ändern"#),
    ("installChecking", r#"Überprüfen…"#),
    ("installClose", r#"Fertig"#),
    (
        "installCloseCancels",
        r#"Installation abbrechen und schließen"#,
    ),
    (
        "installConfirmedRefused",
        r#"Dieses Plugin kann nicht installiert werden"#,
    ),
    ("installConfirmedTitle", r#"Plugin installieren"#),
    (
        "installDescription",
        r#"Geben Sie den Paketnamen des Plugins, die GitHub-Repository-Adresse oder den lokalen Verzeichnispfad ein."#,
    ),
    ("installDetailsHide", r#"Installationsdetails ausblenden"#),
    (
        "installDetailsNoOutput",
        r#"Die Terminalausgabe dieser Installation hat die Details nicht erreicht"#,
    ),
    ("installDetailsShow", r#"Installationsdetails anzeigen"#),
    (
        "installDoneApproved",
        r#"Für {names} zulässige Installationsskripte"#,
    ),
    (
        "installDoneNothing",
        r#"Die Installation ist ohne neue Abhängigkeit abgeschlossen."#,
    ),
    (
        "installDoneOtherVersion",
        r#"Gemäß der Supply-Chain-Sicherheitsrichtlinie von pnpm (minimumReleaseAge) werden Versionen, die jünger als das erforderliche Alter veröffentlicht wurden, nicht automatisch installiert. Daher wurde bei dieser Installation {installed} anstelle der neuesten Version {version} verwendet. Eine neu veröffentlichte Version hat diese Wartezeit nicht durchlaufen und kann unerkannten Schadcode oder Mängel enthalten. Wenn Sie {version} benötigen, deinstallieren Sie die aktuelle Version und installieren Sie dann {exact}, um diese Version anzufordern."#,
    ),
    (
        "installDoneRestart",
        r#"Installiert; Starten Sie DSH neu, um es zu laden. {reason}"#,
    ),
    ("installEdit", r#"Bearbeiten"#),
    ("installEditAria", r#"Zurück zur Bearbeitung"#),
    ("installEnableNow", r#"Jetzt aktivieren"#),
    (
        "installExisting",
        r#"Installieren Sie ein Drittanbieter-Plugin"#,
    ),
    (
        "installExistingDescription",
        r#"Unterstützt npm-Pakete, Git-Repositorys und lokale Verzeichnisse"#,
    ),
    (
        "installFailedEnabling",
        r#"Die Installation wurde abgeschlossen; das Aktivieren des Plugins ist fehlgeschlagen"#,
    ),
    (
        "installFailedTitle",
        r#"Das Plugin konnte nicht installiert werden"#,
    ),
    (
        "installFailureBuildBlocked",
        r#"Die Installationsskripte einer Abhängigkeit benötigen Ihre Erlaubnis, bevor die Installation fortgesetzt werden kann"#,
    ),
    (
        "installFailureBuildBlockedManual",
        r#"pnpm blockierte Installationsskripte; Erlauben Sie sie unter „allowBuilds“ in „pnpm-workspace.yaml“ und versuchen Sie es erneut"#,
    ),
    (
        "installFailureDiskFull",
        r#"Die Festplatte ist voll; Die Installation wurde gestoppt"#,
    ),
    (
        "installFailureGeneric",
        r#"Der Installationsbefehl ist fehlgeschlagen. Die Details sagen warum"#,
    ),
    (
        "installFailureIntegrity",
        r#"Das heruntergeladene Paket hat die Integritätsprüfung nicht bestanden"#,
    ),
    (
        "installFailureNetwork",
        r#"Die Netzwerkverbindung ist fehlgeschlagen"#,
    ),
    (
        "installFailureNetworkAll",
        r#"Es konnte keine Registry erreicht werden (versucht: {registries}). Überprüfen Sie die Netzwerk- oder Proxy-Einstellungen oder ändern Sie die Registrierung und versuchen Sie es erneut."#,
    ),
    (
        "installFailureNetworkHost",
        r#"{host} konnte nicht erreicht werden. Eine GitHub-Adresse oder ein .tgz-Link wird nicht über die Registrierung abgerufen: Dieser Computer muss sie direkt oder über einen Proxy erreichen. Wenn das Plugin auch auf npm veröffentlicht wird, geben Sie stattdessen seinen Paketnamen ein."#,
    ),
    (
        "installFailureNoMatchingVersion",
        r#"Keine Version entspricht der Anfrage"#,
    ),
    (
        "installFailureNotFound",
        r#"Es wurde kein solches Plugin gefunden"#,
    ),
    (
        "installFailurePermission",
        r#"Keine Schreibberechtigung; Das Plugin kann nicht installiert werden"#,
    ),
    (
        "installFailurePnpmMissing",
        r#"pnpm wurde nicht gefunden, daher kann nichts installiert werden"#,
    ),
    (
        "installFailureTimeout",
        r#"Bei der Installation ist eine Zeitüberschreitung aufgetreten"#,
    ),
    (
        "installGitTemplateHint",
        r#"Ersetzen Sie dies durch die tatsächliche Git-Repository-Adresse."#,
    ),
    (
        "installGithubFailedDescription",
        r#"Versuchen Sie es mit einer anderen Installationsquelle."#,
    ),
    (
        "installGithubFailedTitle",
        r#"Auf GitHub kann nicht zugegriffen werden"#,
    ),
    (
        "installGithubTimeoutTitle",
        r#"Zeitüberschreitung bei der GitHub-Verbindung"#,
    ),
    ("installGuideExampleLabel", r#"Beispiel: "#),
    ("installGuideFill", r#"Beispiel verwenden"#),
    (
        "installGuideFillAria",
        r#"Verwenden Sie das Beispiel {example}"#,
    ),
    ("installGuideHide", r#"Verstecke den Leitfaden"#),
    ("installGuideIdExample", r#"dsh-plugin-whale-pet"#),
    (
        "installGuideIdHint",
        r#"Der Plugin-Paketname ist der npm-Paketname (wie dsh-xxx oder @author/plugin): der Teil nach dshplugin add oder pnpm add im README-Installationsbefehl eines Community-Plugins."#,
    ),
    (
        "installGuideIdTitle",
        r#"Geben Sie den NPM-Paketnamen des Plugins ein"#,
    ),
    (
        "installGuideSafety",
        r#"Installieren Sie nur Plugins, denen Sie vertrauen: Sie werden mit Ihren Berechtigungen ausgeführt und können DeepSeek Harness beschädigen oder Ihre Daten preisgeben."#,
    ),
    (
        "installGuideToggle",
        r#"Installationsanleitung und Beispiele"#,
    ),
    ("installLocation", r#"Wird in {dir} installiert"#),
    ("installLogPath", r#"Vollständiges Protokoll: {path}"#),
    ("installPackageLabel", r#"Name des Plugin-Pakets"#),
    (
        "installPathTemplateHint",
        r#"Ersetzen Sie dies durch den tatsächlichen Pfad zu Ihrem lokalen Plugin-Verzeichnis."#,
    ),
    (
        "installProblemInstalled",
        r#"Dieses Plugin ist bereits installiert. Um es zu aktualisieren, deinstallieren Sie es und installieren Sie es erneut"#,
    ),
    (
        "installProblemInvalid",
        r#"Dies ist kein Paketname oder keine Adresse, die installiert werden kann: {reason}"#,
    ),
    (
        "installProblemNetwork",
        r#"Die Plugin-Registrierung konnte nicht erreicht werden; Überprüfen Sie das Netzwerk und versuchen Sie es erneut"#,
    ),
    (
        "installProblemNetworkAll",
        r#"Es konnte keine Registry erreicht werden (versucht: {registries}); Überprüfen Sie die Netzwerk- oder Proxy-Einstellungen oder ändern Sie die Registrierung"#,
    ),
    (
        "installProblemNotBundle",
        r#"Dieses Paket deklariert kein Bundle und kann daher nicht als Plugin installiert werden: {reason}"#,
    ),
    (
        "installProblemNotFound",
        r#"Es wurde kein solches Plugin gefunden"#,
    ),
    (
        "installProblemNotPackage",
        r#"Der Pfad existiert nicht oder ist kein gültiges Plugin-Paket"#,
    ),
    (
        "installProblemShipped",
        r#"Dieses Plugin wird mit DSH geliefert; Durch das Aktualisieren von DSH wird es aktualisiert"#,
    ),
    (
        "installProblemUnknown",
        r#"Das Plugin konnte nicht gefunden werden: {reason}"#,
    ),
    (
        "installReconcile",
        r#"Überprüfen Sie den Installationsstatus"#,
    ),
    (
        "installResultUnconfirmed",
        r#"Das Installationsergebnis wurde nicht empfangen. Überprüfen Sie den Installationsstatus. {reason}"#,
    ),
    ("installRetry", r#"Erneut versuchen"#),
    ("installRun", r#"Installieren"#),
    ("installSpecLabel", r#"Name oder Adresse des Pakets"#),
    (
        "installSpecPlaceholder",
        r#"zum Beispiel dsh-plugin-whale-pet"#,
    ),
    ("installStarting", r#"Installation vorbereiten…"#),
    ("installSubjectGit", r#"Git-Repository"#),
    ("installSubjectPath", r#"Lokales Verzeichnis"#),
    ("installSubjectTarball", r#"Tarball"#),
    ("installTitle", r#"Plugin hinzufügen"#),
    ("installTryAnotherWay", r#"Versuchen Sie es anders"#),
    (
        "installUnconfirmedTitle",
        r#"Installationsstatus unbestätigt"#,
    ),
    (
        "installUnknownDescription",
        r#"Der Host verfügt über keine aktive Installation mit dieser Anforderungs-ID. Überprüfen Sie die Plugin-Liste, bevor Sie es erneut versuchen."#,
    ),
    (
        "installUnknownTitle",
        r#"Installationsergebnis nicht verfügbar"#,
    ),
    (
        "installUpgradeNotice",
        r#"Offizielle On-Demand-Plugins bieten Updates an, wenn ihre Version von DSH abweicht. Um andere Plugins zu aktualisieren, deinstallieren Sie sie und installieren Sie sie erneut."#,
    ),
    (
        "installUseGithubMirror",
        r#"Verwenden Sie einen Spiegel vom chinesischen Festland"#,
    ),
    ("installVersion", r#"Version {version}"#),
    ("installViewTask", r#"Installation ansehen"#),
    ("installedTab", r#"Installiert"#),
    ("installedTitle", r#"Installiert"#),
    ("installingTitle", r#"Plugin installieren…"#),
    (
        "intro",
        r#"Plugins installieren, aktivieren und konfigurieren"#,
    ),
    ("loading", r#"Plugins lesen…"#),
    ("metadataError", r#"Paketmetadatenfehler: {error}"#),
    ("moreAction", r#"Mehr"#),
    ("moreTitle", r#"Experimentelle Plugins"#),
    ("openDetail", r#"Siehe {name}"#),
    (
        "overriddenNotice",
        r#"{name} wurde gespeichert, aber eine Konfiguration mit höherer Priorität überschreibt es, sodass es nicht wirksam ist"#,
    ),
    ("panel", r#"Plugins"#),
    ("partOff", r#"Aus"#),
    ("partToggle", r#"Aktivieren Sie die Komponente {name}"#),
    ("partsCountFailed", r#"{count} ist fehlgeschlagen"#),
    ("partsCountOff", r#"{count} aus"#),
    ("partsCountRunning", r#"{count} läuft"#),
    ("partsCountTotal", r#"{count} insgesamt"#),
    (
        "partsEmpty",
        r#"Dieses Plugin-Paket enthält keine Komponenten."#,
    ),
    ("partsFilter", r#"Komponenten filtern"#),
    ("partsFilterEmpty", r#"Keine Komponentenübereinstimmungen."#),
    ("partsLabel", r#"Komponenten"#),
    (
        "reasonAlreadyInstalled",
        r#"Dieses Paket ist bereits installiert; Deinstallieren Sie es, bevor Sie eine andere Version installieren."#,
    ),
    (
        "reasonAmbiguousInstall",
        r#"Welches Paket installiert wurde, lässt sich anhand der Abhängigkeitsänderung nicht erkennen."#,
    ),
    (
        "reasonBundleInUse",
        r#"Andere Konfigurationen verwenden weiterhin die Komponenten dieses Bundles; Schalten Sie sie zuerst aus."#,
    ),
    (
        "reasonIncompatibleInstall",
        r#"Installieren Sie eine mit diesem DSH kompatible Plugin-Version."#,
    ),
    (
        "reasonIncompatibleInstalled",
        r#"Deinstallieren Sie es und installieren Sie eine mit diesem DSH kompatible Version."#,
    ),
    (
        "reasonIncompatibleVersion",
        r#"{plugin} ist nicht kompatibel mit DSH {runtime} (erfordert {requirements}); Die Ausführung kann zu Abstürzen oder Datenverlust führen."#,
    ),
    (
        "reasonIncompatibleVersionUnnamed",
        r#"Dieses Plugin ist nicht mit der laufenden DSH-Version kompatibel. Die Ausführung kann zu Abstürzen oder Datenverlust führen."#,
    ),
    (
        "reasonInvalidSpec",
        r#"Geben Sie einen gültigen Paketnamen oder eine gültige Paketadresse ein."#,
    ),
    ("reasonLabel", r#"Grund"#),
    (
        "reasonManagementRequired",
        r#"Das Plugin-Management braucht es; Es kann nicht ausgeschaltet oder deinstalliert werden."#,
    ),
    (
        "reasonNotBundle",
        r#"Dieses Paket deklariert kein Bundle und kann daher nicht als Plugin verwaltet werden."#,
    ),
    (
        "reasonNotRemovable",
        r#"Dieses Paket gehört nicht dem Profil oder die Plugin-Verwaltung benötigt es."#,
    ),
    (
        "reasonOperationError",
        r#"Der Host hat einen Fehler gemeldet."#,
    ),
    (
        "reasonStaleApproval",
        r#"Die ausstehenden Drehbuchgenehmigungen haben sich geändert; Installieren Sie es erneut, um sie zu aktualisieren."#,
    ),
    (
        "reasonStopProfile",
        r#"Dieses Profil läuft ohne HMR; Stoppen Sie es und deinstallieren Sie das Paket mit dem dsh-Plugin."#,
    ),
    (
        "reasonUnaddressable",
        r#"Der Profil-Patch kann dieses Problem nicht eindeutig beheben."#,
    ),
    (
        "reasonUnexpectedPackage",
        r#"Die Plugin-Quelle hat ein anderes Paket oder eine andere Version als angefordert installiert; die Installation wurde rückgängig gemacht. Melden Sie dies dem Herausgeber des Plugins oder dem Betreuer des Plugin-Index."#,
    ),
    ("reasonUnknownPlugin", r#"Kein solches Plugin."#),
    (
        "reasonUnsupportedPlatform",
        r#"Dieses Plugin unterstützt das Betriebssystem, auf dem DSH läuft, nicht."#,
    ),
    ("refresh", r#"Aktualisieren"#),
    (
        "refreshError",
        r#"Aktualisierung fehlgeschlagen. Bitte versuchen Sie es erneut."#,
    ),
    ("registryCustom", r#"Benutzerdefinierte Adresse"#),
    (
        "registryCustomHint",
        r#"Geben Sie eine interne oder private NPM-Registrierungsadresse ein, beginnend mit http:// oder https://.. Wenn eine Anmeldung erforderlich ist, speichern Sie die Anmeldeinformationen in ~/.npmrc auf diesem Computer."#,
    ),
    (
        "registryCustomInvalid",
        r#"Geben Sie eine Adresse ein, die mit http:// oder https:// beginnt."#,
    ),
    ("registryCustomPlaceholder", r#"https://npm.example.com/"#),
    ("registryDefault", r#"Standardregistrierung"#),
    (
        "registryLegend",
        r#"Die NPM-Registrierung, aus der das Plugin heruntergeladen wird"#,
    ),
    ("registryListSeparator", r#", "#),
    ("registryNpmmirror", r#"Spiegel vom chinesischen Festland"#),
    ("registryOfficial", r#"Offizielle npm-Registrierung"#),
    ("registryToggle", r#"Registrierung"#),
    (
        "restartNotice",
        r#"Starten Sie DSH neu, um die Änderung zu übernehmen. {reason}"#,
    ),
    (
        "restartReasonHostModule",
        r#"Die Änderung erreicht die geladenen Module DSH selbst."#,
    ),
    (
        "restartReasonModuleComparison",
        r#"DSH konnte die geladenen Plugins nicht mit ihren Dateien vergleichen."#,
    ),
    (
        "restartReasonNoHmr",
        r#"Dieses Profil wendet Änderungen nur beim Start an."#,
    ),
    (
        "restartReasonPackageMoved",
        r#"Ein installiertes Paket wird nun in ein anderes Verzeichnis aufgelöst, oder die Änderung ersetzt ein Paket, das die DSH-Installation bereitstellt. Deinstallieren Sie ein Paket, bevor Sie es von einem anderen Speicherort installieren."#,
    ),
    (
        "restartReasonUnmanagedPlugin",
        r#"Die Änderung betrifft ein Plugin, das außerhalb der Plugin-Liste ausgeführt wird."#,
    ),
    ("retry", r#"Erneut versuchen"#),
    ("rowPhaseActive", r#"Laufen"#),
    ("rowPhaseFailed", r#"Problem"#),
    ("rowPhaseLoading", r#"Laden"#),
    ("rowPhasePending", r#"Warten auf Abhängigkeiten"#),
    ("rowPhaseUnloading", r#"Entladen"#),
    ("rowStateIdle", r#"Läuft nicht"#),
    ("sentenceSeparator", r#"  "#),
    ("settingsEntry", r#"Plugins"#),
    ("sourceBuiltIn", r#"Eingebaut"#),
    ("sourceNotInstalled", r#"Nicht installiert"#),
    ("sourceSpec", r#"Codequelle"#),
    ("sourceTargetSpec", r#"Quelle hierfür DSH"#),
    ("sourceTargetVersion", r#"Version für dieses DSH"#),
    ("sourceTitle", r#"Quelle"#),
    ("sourceVersion", r#"Aktuelle Version"#),
    ("statusBeta", r#"Experimentell"#),
    ("statusMissingFiles", r#"Paket nicht verfügbar"#),
    ("statusNotInstalled", r#"Nicht installiert"#),
    ("statusNotRunning", r#"Läuft nicht"#),
    ("statusProblem", r#"Problem"#),
    ("statusUpdateAvailable", r#"Update verfügbar"#),
    ("tabsLabel", r#"Plugin-Ansichten"#),
    ("terminalCollapse", r#"Einklappen"#),
    ("terminalCollapseAria", r#"Ausgabe reduzieren"#),
    ("terminalCommandLine", r#"Befehlszeile {n}"#),
    ("terminalCopied", r#"Kopiert"#),
    ("terminalCopy", r#"Kopieren"#),
    ("terminalDone", r#"Fertig"#),
    ("terminalExitCode", r#"Exit-Code {code}"#),
    ("terminalExpand", r#"… {n} weitere Zeilen"#),
    (
        "terminalExpandAria",
        r#"Erweitern Sie die verbleibenden {n}-Ausgabezeilen"#,
    ),
    ("terminalFailed", r#"Fehlgeschlagen"#),
    ("terminalNoExitCode", r#"kein Exit-Code"#),
    ("terminalNoOutput", r#"Keine Ausgabe"#),
    ("terminalRunning", r#"Laufen"#),
    ("terminalSignal", r#"Signal {signal}"#),
    ("title", r#"Plugins"#),
    (
        "unavailable",
        r#"Diese Bereitstellung läuft ohne verwaltbares Profil, daher können hier keine Plugins installiert oder gewechselt werden."#,
    ),
    ("uninstall", r#"Deinstallieren"#),
    ("uninstallLabel", r#"Deinstallieren Sie {name}"#),
    ("update", r#"Aktualisieren"#),
    (
        "updateBroken",
        r#"Aktualisierung fehlgeschlagen; Das Plugin ist nicht installiert"#,
    ),
    (
        "updateBrokenDetail",
        r#"Die Installation von {to} ist fehlgeschlagen, und auch die erneute Installation von {from} schlug fehl. Installieren Sie {name} erneut über Plugin hinzufügen."#,
    ),
    (
        "updateDescription",
        r#"Das Update ersetzt {from} durch {to}; Das Plugin stoppt möglicherweise kurzzeitig. Wenn die Installation fehlschlägt, bleibt {from} erhalten oder wird erneut installiert."#,
    ),
    ("updateDone", r#"Aktualisiert auf {version}"#),
    ("updateDoneDetail", r#"Die neue Version läuft."#),
    ("updateFinish", r#"Fertig"#),
    (
        "updateKept",
        r#"Konnte nicht auf {version} aktualisiert werden"#,
    ),
    (
        "updateKeptDetail",
        r#"{from} wurde nicht entfernt und wird weiterhin verwendet. {reason}"#,
    ),
    ("updateLabel", r#"Aktualisieren Sie {name}"#),
    ("updateLost", r#"Das Update-Ergebnis ist unbekannt"#),
    (
        "updateLostDetail",
        r#"Die Verbindung zu DSH wurde unterbrochen: {reason}. Aktualisieren Sie die Plugin-Liste, um die installierte Version anzuzeigen."#,
    ),
    ("updateOutput", r#"Installationsausgabe anzeigen"#),
    (
        "updateRefused",
        r#"Aktualisierung auf {version} nicht möglich"#,
    ),
    (
        "updateRemoveFailed",
        r#"{version} konnte nicht entfernt werden"#,
    ),
    (
        "updateRestart",
        r#"{version} installiert; es wird erst nach einem Neustart wirksam"#,
    ),
    (
        "updateRestored",
        r#"Aktualisierung fehlgeschlagen; wiederhergestellt {version}"#,
    ),
    (
        "updateRestoredDetail",
        r#"{to} konnte nicht installiert werden; {from} wurde erneut installiert."#,
    ),
    ("updateRunning", r#"Aktualisierung"#),
    ("updateSource", r#"Installieren von"#),
    ("updateStepChecking", r#"Überprüfen Sie {version}"#),
    (
        "updateStepInstalling",
        r#"Installieren Sie {version} von {source}"#,
    ),
    (
        "updateStepRemoving",
        r#"Stoppen und entfernen Sie {version}"#,
    ),
    (
        "updateStepRestoring",
        r#"Installieren Sie {version} erneut"#,
    ),
    ("updateTitle", r#"Aktualisieren Sie {name}"#),
    ("updatesAvailable", r#"Verfügbare Updates: {count}"#),
    (
        "updatesFailed",
        r#"Einige Plugins konnten nicht überprüft werden"#,
    ),
    ("updatesNone", r#"Alle Plugins sind auf dem neuesten Stand"#),
    ("versionTag", r#"v{version}"#),
    ("versionsAvailable", r#"Update auf {version} verfügbar"#),
    (
        "versionsBlocked",
        r#"Neuere Versionen benötigen ein DSH-Update"#,
    ),
    (
        "versionsBlockedDetail",
        r#"{version} benötigt {peers}; dieser DSH ist {runtime}"#,
    ),
    ("versionsCheckedAt", r#"Zuletzt überprüft bei {time}"#),
    ("versionsCheckedAtLabel", r#"Geprüft bei"#),
    ("versionsChecking", r#"Suche nach Updates"#),
    ("versionsCollapse", r#"Einklappen"#),
    ("versionsDeprecatedTag", r#"Veraltet"#),
    ("versionsDetails", r#"Details"#),
    (
        "versionsFailedNetwork",
        r#"Die Registrierung konnte nicht erreicht werden"#,
    ),
    (
        "versionsFailedOther",
        r#"Es konnte nicht nach Updates gesucht werden"#,
    ),
    (
        "versionsFallbackHint",
        r#"{registry} konnte nicht erreicht werden; Die Liste stammt aus einer Fallback-Registrierung"#,
    ),
    ("versionsFallbackTag", r#"Rückfall"#),
    ("versionsInstalledTag", r#"Installiert"#),
    ("versionsLatest", r#"Auf dem neuesten Stand"#),
    ("versionsNeedsDsh", r#"Benötigt {peers}"#),
    ("versionsNewerCount", r#"{count} neuer"#),
    (
        "versionsNoneInstallable",
        r#"Keine neuere Version zur direkten Installation"#,
    ),
    (
        "versionsNoneInstallableDetail",
        r#"Die neueren Versionen sind veraltet, Vorabversionen oder deklarieren kein Bundle. Erweitern Sie, um sie zu sehen"#,
    ),
    (
        "versionsNotBundle",
        r#"Diese Version deklariert kein Bundle und kann nicht installiert werden"#,
    ),
    (
        "versionsOmitted",
        r#"{count} Weitere Versionen, die neuer als die installierte sind, werden nicht aufgeführt"#,
    ),
    ("versionsPrereleaseTag", r#"Vorabversion"#),
    ("versionsPrimaryTag", r#"Erstens"#),
    ("versionsProblemNetwork", r#"Unerreichbar"#),
    ("versionsProblemNotFound", r#"Nicht gefunden"#),
    ("versionsProblemUnknown", r#"Fehlgeschlagen"#),
    ("versionsPublished", r#"Veröffentlicht {date}"#),
    ("versionsRecheck", r#"Überprüfen Sie es noch einmal"#),
    ("versionsRegistry", r#"Registrierung"#),
    ("versionsShowPrerelease", r#"Vorabversionen anzeigen"#),
    ("versionsTitle", r#"Versionen"#),
    ("versionsUpdateLabel", r#"Update auf {version}"#),
];
