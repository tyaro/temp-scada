//! 段階 2 D3: the Windows Defender Firewall rules the LAN needs, as
//! information and administrator commands, and whether they are there (read
//! only). Design `docs/design/runtime/scada-server-terminal-connection.md`
//! §4.2 / §4.5.
//!
//! The app never changes the firewall: it shows the rules' values and the
//! PowerShell an administrator runs (in an elevated PowerShell), and reads
//! whether the rules exist without elevation. Making the rules from the app
//! through UAC (Banto ADR-0021 stage 2, a helper) is later.
//!
//! Two rules, both Inbound / Allow / Program = this executable / Profile =
//! Private and Domain / RemoteAddress = LocalSubnet:
//!
//! - [`FirewallRuleKind::LanTcp`] `<identifier>.lan.tcp.program`: TCP without
//!   a LocalPort (the server's LAN HTTPS listener; the port may change, so
//!   the rule follows the executable, and allows every TCP port it listens
//!   on - the screen says so).
//! - [`FirewallRuleKind::Mdns`] `<identifier>.lan.udp.mdns`: UDP 5353
//!   (the server answers mDNS questions, a terminal receives the answers).
//!   The OS's own "mDNS (UDP-In)" rules only cover the DNS Client service in
//!   svchost, not this executable.
//!
//! Patterned on Banto `v11.1.0`
//! `apps/admin-template/src/routes/(app)/settings/firewallInfo.ts` (rule
//! names, the command shape, the PowerShell literal) and
//! `apps/admin-template/src-tauri/src/firewall_status.rs` (the fixed
//! read-only script, "a failed read is not a missing rule", ownership judged
//! by the rule's values, not its name). Differences: the profile is Private
//! and Domain (this design §4.2; ADR-0021 has Private only), there is a UDP
//! rule for mDNS, and only the local (PersistentStore) rule is read (no
//! ActiveStore / enforcement / policy source).
//!
//! Codes and values only: the screen builds every text.

use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

/// The mDNS port (RFC 6762).
pub const MDNS_PORT: u16 = 5353;
/// The network profiles of every rule, as `New-NetFirewallRule -Profile`
/// takes them. The same networks the advertisement and the browse use.
pub const FIREWALL_PROFILES: [&str; 2] = ["Private", "Domain"];
/// `-RemoteAddress LocalSubnet`: the subnets of every interface of this PC
/// (VPN adapters included), resolved by Windows.
pub const FIREWALL_REMOTE_ADDRESS: &str = "LocalSubnet";
/// How long the read may take before it is `unknown`/`timeout`. PowerShell's
/// start and the NetSecurity module's first load can take over 10 s on a
/// cold PC (Banto PR #465).
pub const FIREWALL_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

const ANY: &str = "Any";

/// Which rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FirewallRuleKind {
    /// The server's LAN HTTPS listener (TCP, any port of this executable).
    LanTcp,
    /// mDNS (UDP 5353), for the server's advertisement and a terminal's browse.
    Mdns,
}

impl FirewallRuleKind {
    pub const ALL: [FirewallRuleKind; 2] = [FirewallRuleKind::LanTcp, FirewallRuleKind::Mdns];

    fn protocol(self) -> &'static str {
        match self {
            Self::LanTcp => "TCP",
            Self::Mdns => "UDP",
        }
    }

    fn local_port(self) -> Option<u16> {
        match self {
            Self::LanTcp => None,
            Self::Mdns => Some(MDNS_PORT),
        }
    }

    fn name_suffix(self) -> &'static str {
        match self {
            Self::LanTcp => "lan.tcp.program",
            Self::Mdns => "lan.udp.mdns",
        }
    }

    fn display_suffix(self) -> &'static str {
        match self {
            Self::LanTcp => "LAN (TCP-In, program)",
            Self::Mdns => "LAN mDNS (UDP-In 5353)",
        }
    }
}

/// A rule as the administrator command creates it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallRule {
    pub kind: FirewallRuleKind,
    /// `-Name`: the rule's identity (a re-run does not add a duplicate).
    pub name: String,
    /// `-Group`: the bundle identifier.
    pub group: String,
    pub display_name: String,
    pub direction: &'static str,
    pub action: &'static str,
    pub protocol: &'static str,
    /// `None` = any port (not given).
    pub local_port: Option<u16>,
    pub profiles: [&'static str; 2],
    pub remote_address: &'static str,
    /// This executable's absolute path; `None` when it is not known (then no
    /// add command).
    pub program: Option<String>,
}

/// Tauri's bundle identifier alphabet (ASCII letters, digits, `-` and `.`),
/// starting with a letter or digit, at most 255 characters (Banto
/// `firewallInfo.ts::isValidAppIdentifier`).
pub fn is_valid_identifier(identifier: &str) -> bool {
    let bytes = identifier.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 255
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'.')
}

/// The rule of `kind` for the app `identifier` and its executable `program`.
/// `None` when the identifier is not valid (no name, nothing to read).
pub fn firewall_rule(
    identifier: &str,
    program: Option<&str>,
    kind: FirewallRuleKind,
) -> Option<FirewallRule> {
    if !is_valid_identifier(identifier) {
        return None;
    }
    Some(FirewallRule {
        kind,
        name: format!("{identifier}.{}", kind.name_suffix()),
        group: identifier.to_owned(),
        display_name: format!("{identifier} {}", kind.display_suffix()),
        direction: "Inbound",
        action: "Allow",
        protocol: kind.protocol(),
        local_port: kind.local_port(),
        profiles: FIREWALL_PROFILES,
        remote_address: FIREWALL_REMOTE_ADDRESS,
        program: program.filter(|p| !p.is_empty()).map(str::to_owned),
    })
}

/// Both rules (`None` for an invalid identifier).
pub fn firewall_rules(identifier: &str, program: Option<&str>) -> Option<Vec<FirewallRule>> {
    FirewallRuleKind::ALL
        .iter()
        .map(|kind| firewall_rule(identifier, program, *kind))
        .collect()
}

/// `value` as a PowerShell single-quoted literal: wrapped in `'` with every
/// single-quote character (ASCII `'` and U+2018-U+201B, which PowerShell also
/// takes as one) doubled. Nothing expands inside (`$`, `$(...)`, backticks).
/// `None` when `value` has a control character (a line break would split the
/// pasted command). Banto `firewallInfo.ts::quotePowerShellLiteral`.
pub fn quote_powershell_literal(value: &str) -> Option<String> {
    if value.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    Some(out)
}

/// The administrator command that creates `rule` when no rule of its name
/// exists, and only warns otherwise (it never changes or removes a rule: an
/// existing one may have been changed by an administrator, Banto PR #463).
/// One line, so it pastes as one. `None` without the executable's path.
pub fn add_command(rule: &FirewallRule) -> Option<String> {
    let name = quote_powershell_literal(&rule.name)?;
    let display = quote_powershell_literal(&rule.display_name)?;
    let group = quote_powershell_literal(&rule.group)?;
    let program = quote_powershell_literal(rule.program.as_deref()?)?;
    let warning = quote_powershell_literal(&format!(
        "A firewall rule named {} already exists, so nothing was changed. Check it with Get-NetFirewallRule -Name '{}' | Format-List.",
        rule.name, rule.name
    ))?;
    let port = rule
        .local_port
        .map(|port| format!(" -LocalPort {port}"))
        .unwrap_or_default();
    Some(format!(
        "$n = {name}; if (Get-NetFirewallRule -Name $n -ErrorAction SilentlyContinue) {{ Write-Warning {warning} }} else {{ New-NetFirewallRule -Name $n -DisplayName {display} -Group {group} -Direction {dir} -Action {action} -Program {program} -Protocol {protocol}{port} -Profile {profiles} -RemoteAddress {remote} }}",
        dir = rule.direction,
        action = rule.action,
        protocol = rule.protocol,
        profiles = rule.profiles.join(","),
        remote = rule.remote_address,
    ))
}

/// The fields that decide whether a rule on this PC is ours. One list for
/// both the state ([`compare`]) and the remove command ([`remove_command`]),
/// so the two cannot drift apart. The first nine are the values the add
/// command sets; the rest are the scope an administrator can narrow or widen
/// (listening address, remote port, interface, service, users, ...) and must
/// be at the default New-NetFirewallRule leaves. The list follows Banto
/// ADR-0021 decision 6 (`elev/src/rules.rs` `expected_fields`, tag v11.1.0).
pub const OWNERSHIP_FIELDS: [FirewallField; 29] = [
    FirewallField::Group,
    FirewallField::Enabled,
    FirewallField::Direction,
    FirewallField::Action,
    FirewallField::Protocol,
    FirewallField::LocalPort,
    FirewallField::Profile,
    FirewallField::Program,
    FirewallField::RemoteAddress,
    FirewallField::EdgeTraversalPolicy,
    FirewallField::LooseSourceMapping,
    FirewallField::LocalOnlyMapping,
    FirewallField::Owner,
    FirewallField::Platform,
    FirewallField::RemoteDynamicKeywordAddresses,
    FirewallField::Package,
    FirewallField::RemotePort,
    FirewallField::IcmpType,
    FirewallField::DynamicTarget,
    FirewallField::LocalAddress,
    FirewallField::InterfaceType,
    FirewallField::InterfaceAlias,
    FirewallField::Service,
    FirewallField::Authentication,
    FirewallField::Encryption,
    FirewallField::OverrideBlockRules,
    FirewallField::LocalUser,
    FirewallField::RemoteUser,
    FirewallField::RemoteMachine,
];

/// A scope field: read from the object `source` of the rule (`$r` the rule,
/// `$pf` port, `$af` address, `$app` application, `$tf` interface type, `$nf`
/// interface, `$sf` service, `$xf` security filter) as `source.property`, and
/// expected to be `expected` as a set (empty = unset), as `New-NetFirewallRule`
/// leaves it. Case, order and blanks carry no meaning.
struct ScopeField {
    field: FirewallField,
    source: &'static str,
    property: &'static str,
    expected: &'static [&'static str],
}

const fn scope(
    field: FirewallField,
    source: &'static str,
    property: &'static str,
    expected: &'static [&'static str],
) -> ScopeField {
    ScopeField {
        field,
        source,
        property,
        expected,
    }
}

const SCOPE_FIELDS: [ScopeField; 20] = [
    scope(
        FirewallField::EdgeTraversalPolicy,
        "$r",
        "EdgeTraversalPolicy",
        &["Block"],
    ),
    scope(
        FirewallField::LooseSourceMapping,
        "$r",
        "LooseSourceMapping",
        &["False"],
    ),
    scope(
        FirewallField::LocalOnlyMapping,
        "$r",
        "LocalOnlyMapping",
        &["False"],
    ),
    scope(FirewallField::Owner, "$r", "Owner", &[]),
    scope(FirewallField::Platform, "$r", "Platform", &[]),
    // Newer Windows only: a missing property reads as empty, the same as unset.
    scope(
        FirewallField::RemoteDynamicKeywordAddresses,
        "$r",
        "RemoteDynamicKeywordAddresses",
        &[],
    ),
    scope(FirewallField::Package, "$app", "Package", &[]),
    scope(FirewallField::RemotePort, "$pf", "RemotePort", &[ANY]),
    scope(FirewallField::IcmpType, "$pf", "IcmpType", &[ANY]),
    scope(FirewallField::DynamicTarget, "$pf", "DynamicTarget", &[ANY]),
    scope(FirewallField::LocalAddress, "$af", "LocalAddress", &[ANY]),
    scope(FirewallField::InterfaceType, "$tf", "InterfaceType", &[ANY]),
    scope(
        FirewallField::InterfaceAlias,
        "$nf",
        "InterfaceAlias",
        &[ANY],
    ),
    scope(FirewallField::Service, "$sf", "Service", &[ANY]),
    scope(
        FirewallField::Authentication,
        "$xf",
        "Authentication",
        &["NotRequired"],
    ),
    scope(
        FirewallField::Encryption,
        "$xf",
        "Encryption",
        &["NotRequired"],
    ),
    scope(
        FirewallField::OverrideBlockRules,
        "$xf",
        "OverrideBlockRules",
        &["False"],
    ),
    scope(FirewallField::LocalUser, "$xf", "LocalUser", &[ANY]),
    scope(FirewallField::RemoteUser, "$xf", "RemoteUser", &[ANY]),
    scope(FirewallField::RemoteMachine, "$xf", "RemoteMachine", &[ANY]),
];

impl ScopeField {
    /// The key of this field in the probe script's JSON (the field's code).
    fn key(&self) -> String {
        serde_json::to_value(self.field)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// The PowerShell expression of the normalized value list as one string:
    /// trimmed, blanks dropped, lower-cased, sorted, joined with commas. No
    /// expected value contains a comma, so equality is set equality.
    fn normalized_value(&self) -> String {
        format!(
            "((@(@({}.{}) | Where-Object {{ $null -ne $_ }} | ForEach-Object {{ ([string]$_).Trim().ToLowerInvariant() }} | Where-Object {{ $_ }}) | Sort-Object) -join ',')",
            self.source, self.property
        )
    }

    fn expected_normalized(&self) -> String {
        let mut want: Vec<String> = self.expected.iter().map(|v| v.to_lowercase()).collect();
        want.sort();
        want.join(",")
    }
}

fn scope_field(field: FirewallField) -> Option<&'static ScopeField> {
    SCOPE_FIELDS.iter().find(|s| s.field == field)
}

/// The PowerShell condition that is true when `field` of the rule read into
/// `$r` (with `$app`, `$pf`, `$af` its filters) does NOT match `rule`. The same
/// comparisons as [`compare`]: the group exactly, the rest ignoring case, the
/// profile as a set, the port and address as exactly one value. `None` when a
/// value cannot be quoted or `rule` has no program path.
fn ownership_mismatch(field: FirewallField, rule: &FirewallRule) -> Option<String> {
    let q = |value: &str| quote_powershell_literal(value);
    Some(match field {
        FirewallField::Group => format!("$r.Group -cne {}", q(&rule.group)?),
        FirewallField::Enabled => "[string]$r.Enabled -ne 'True'".to_owned(),
        FirewallField::Direction => format!("[string]$r.Direction -ne {}", q(rule.direction)?),
        FirewallField::Action => format!("[string]$r.Action -ne {}", q(rule.action)?),
        FirewallField::Protocol => format!("[string]$pf.Protocol -ne {}", q(rule.protocol)?),
        FirewallField::LocalPort => {
            let port = rule
                .local_port
                .map(|p| p.to_string())
                .unwrap_or_else(|| ANY.to_owned());
            format!(
                "@($pf.LocalPort).Count -ne 1 -or [string]@($pf.LocalPort)[0] -ne {}",
                q(&port)?
            )
        }
        FirewallField::Profile => {
            let mut want: Vec<String> = rule.profiles.iter().map(|p| (*p).to_owned()).collect();
            want.sort_by_key(|p| p.to_ascii_lowercase());
            format!(
                "(@(([string]$r.Profile -split ',') | ForEach-Object {{ $_.Trim() }} | Where-Object {{ $_ }} | Sort-Object) -join ',') -ne {}",
                q(&want.join(","))?
            )
        }
        FirewallField::Program => {
            format!("[string]$app.Program -ne {}", q(rule.program.as_deref()?)?)
        }
        FirewallField::RemoteAddress => format!(
            "@($af.RemoteAddress).Count -ne 1 -or [string]@($af.RemoteAddress)[0] -ne {}",
            q(rule.remote_address)?
        ),
        scope_only => {
            let scope = scope_field(scope_only)?;
            format!(
                "{} -ne {}",
                scope.normalized_value(),
                q(&scope.expected_normalized())?
            )
        }
    })
}

/// The administrator command that removes `rule`. It reads the rule of this
/// name at run time and removes it ONLY when exactly one exists and every
/// field of [`OWNERSHIP_FIELDS`] (group, program = this executable,
/// direction, action, protocol, port, profile, remote address, enabled, and the
/// scope fields such as local address, remote port, interface, service, users)
/// matches what the add command creates; otherwise it warns and changes
/// nothing (a rule of another install, or one an administrator changed, is not
/// ours to remove). One line. `None` without the executable's path (ownership
/// cannot be told).
pub fn remove_command(rule: &FirewallRule) -> Option<String> {
    let name = quote_powershell_literal(&rule.name)?;
    let checks = OWNERSHIP_FIELDS
        .iter()
        .map(|field| {
            let label = serde_json::to_value(field).ok()?;
            let label = quote_powershell_literal(label.as_str()?)?;
            let cond = ownership_mismatch(*field, rule)?;
            Some(format!("if ({cond}) {{ $bad += {label} }}"))
        })
        .collect::<Option<Vec<_>>>()?
        .join("; ");
    Some(format!(
        "& {{ $ErrorActionPreference = 'Stop'; $n = {name}; try {{ $found = @(Get-NetFirewallRule -Name $n -ErrorAction SilentlyContinue); if ($found.Count -eq 0) {{ Write-Warning 'No such rule, so nothing was removed.'; return }}; if ($found.Count -ne 1) {{ Write-Warning 'More than one rule has this name, so nothing was removed.'; return }}; $r = $found[0]; $app = $r | Get-NetFirewallApplicationFilter; $pf = $r | Get-NetFirewallPortFilter; $af = $r | Get-NetFirewallAddressFilter; $tf = $r | Get-NetFirewallInterfaceTypeFilter; $nf = $r | Get-NetFirewallInterfaceFilter; $sf = $r | Get-NetFirewallServiceFilter; $xf = $r | Get-NetFirewallSecurityFilter }} catch {{ Write-Warning ('Could not read the rule, so nothing was removed: ' + $_.Exception.Message); return }}; $bad = @(); {checks}; if ($bad.Count -gt 0) {{ Write-Warning ('The rule differs from the one this app creates (' + ($bad -join ', ') + '), so nothing was removed. Check it by hand first.'); return }}; Remove-NetFirewallRule -Name $n }}"
    ))
}

/// The fixed read-only script. `{NAMES}` is replaced with the quoted rule
/// names (comma-separated). Patterned on Banto `firewall_status.rs`
/// `PROBE_SCRIPT`: the cmdlets must exist (else exit 3, a failed read), a
/// rule is `missing` only when the lookup itself answered "no such rule"
/// (`CmdletizationQuery_NotFound_*` of `Get-NetFirewallRule`), `error` for
/// anything else, and the JSON is escaped to ASCII so the console code page
/// cannot mangle a path. Reads the default (PersistentStore) store only.
const PROBE_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
try { $null = Get-Command -Name Get-NetFirewallRule, Get-NetFirewallApplicationFilter, Get-NetFirewallPortFilter, Get-NetFirewallAddressFilter, Get-NetFirewallInterfaceTypeFilter, Get-NetFirewallInterfaceFilter, Get-NetFirewallServiceFilter, Get-NetFirewallSecurityFilter -ErrorAction Stop } catch { exit 3 }
function Test-ScadaNotFound($e) { ([string]$e.Exception.GetType().FullName -eq 'Microsoft.PowerShell.Cmdletization.Cim.CimJobException') -and ($e.CategoryInfo.Category -eq [System.Management.Automation.ErrorCategory]::ObjectNotFound) -and ([string]$e.FullyQualifiedErrorId -like 'CmdletizationQuery_NotFound_*,Get-NetFirewallRule') }
function S($v) { $a = @(foreach ($x in @($v)) { if ($null -ne $x) { [string]$x } }); return ,$a }
function Read-ScadaRule([string]$name) {
  try { $found = @(Get-NetFirewallRule -Name $name -ErrorAction Stop) }
  catch { if (Test-ScadaNotFound $_) { return @{ s = 'missing' } }; return @{ s = 'error' } }
  if ($found.Count -ne 1) { return @{ s = 'error' } }
  $r = $found[0]
  try {
    $app = $r | Get-NetFirewallApplicationFilter -ErrorAction Stop
    $pf = $r | Get-NetFirewallPortFilter -ErrorAction Stop
    $af = $r | Get-NetFirewallAddressFilter -ErrorAction Stop
    $tf = $r | Get-NetFirewallInterfaceTypeFilter -ErrorAction Stop
    $nf = $r | Get-NetFirewallInterfaceFilter -ErrorAction Stop
    $sf = $r | Get-NetFirewallServiceFilter -ErrorAction Stop
    $xf = $r | Get-NetFirewallSecurityFilter -ErrorAction Stop
  } catch { return @{ s = 'error' } }
  return @{ s = 'present'; group = [string]$r.Group; enabled = [string]$r.Enabled; direction = [string]$r.Direction; action = [string]$r.Action; profile = [string]$r.Profile; program = [string]$app.Program; protocol = [string]$pf.Protocol; localPort = @($pf.LocalPort | ForEach-Object { [string]$_ }); remoteAddress = @($af.RemoteAddress | ForEach-Object { [string]$_ }); {SCOPE} }
}
$out = @{}
foreach ($n in @({NAMES})) { $out[$n] = Read-ScadaRule $n }
$json = ConvertTo-Json -InputObject $out -Compress -Depth 4
$sb = New-Object System.Text.StringBuilder
foreach ($c in $json.ToCharArray()) { if ([int]$c -lt 128) { [void]$sb.Append($c) } else { [void]$sb.AppendFormat('\u{0:x4}', [int]$c) } }
[Console]::Out.Write($sb.ToString())
"#;

/// The read-only script for `rules` (`None` if a name cannot be quoted; it
/// always can for names from [`firewall_rule`]).
pub fn probe_script(rules: &[FirewallRule]) -> Option<String> {
    let names = rules
        .iter()
        .map(|rule| quote_powershell_literal(&rule.name))
        .collect::<Option<Vec<_>>>()?;
    let scope = SCOPE_FIELDS
        .iter()
        .map(|s| format!("{} = (S {}.{})", s.key(), s.source, s.property))
        .collect::<Vec<_>>()
        .join("; ");
    Some(
        PROBE_SCRIPT
            .replace("{NAMES}", &names.join(", "))
            .replace("{SCOPE}", &scope),
    )
}

/// Why a rule's state could not be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FirewallUnknownReason {
    /// This host is not Windows.
    NotWindows,
    /// The app identifier is not valid, so no rule name exists.
    InvalidIdentifier,
    /// PowerShell could not be started.
    LaunchFailed,
    /// The read did not finish within [`FIREWALL_PROBE_TIMEOUT`].
    Timeout,
    /// PowerShell reported an error (anything but "no such rule").
    QueryFailed,
    /// The output was not what the script prints.
    UnreadableOutput,
}

/// A value of an existing rule that differs from what the command creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FirewallField {
    Group,
    Enabled,
    Direction,
    Action,
    Protocol,
    LocalPort,
    Profile,
    Program,
    RemoteAddress,
    EdgeTraversalPolicy,
    LooseSourceMapping,
    LocalOnlyMapping,
    Owner,
    Platform,
    RemoteDynamicKeywordAddresses,
    Package,
    RemotePort,
    IcmpType,
    DynamicTarget,
    LocalAddress,
    InterfaceType,
    InterfaceAlias,
    Service,
    Authentication,
    Encryption,
    OverrideBlockRules,
    LocalUser,
    RemoteUser,
    RemoteMachine,
}

/// The state of one rule. Having the rule is not "reachable" (Banto ADR-0021
/// decision 11): the screen never says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum FirewallRuleState {
    /// No rule of the name.
    Missing,
    /// A rule of the name with exactly the values the command creates.
    Present,
    /// A rule of the name with other values (another install's executable,
    /// a profile widened by an administrator, disabled, ...): not ours.
    Conflict { mismatches: Vec<FirewallField> },
    /// Could not be read (never reported as missing).
    Unknown { reason: FirewallUnknownReason },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallRuleStatus {
    pub kind: FirewallRuleKind,
    pub name: String,
    #[serde(flatten)]
    pub state: FirewallRuleState,
}

/// Reads the firewall (blocking): the script's stdout, or why not.
pub type FirewallReader = dyn Fn(&str) -> Result<String, FirewallUnknownReason> + Send + Sync;

/// The state of each of `rules`, read through `read` (the platform's
/// [`read_firewall`] or a fake in tests).
pub fn firewall_status(rules: &[FirewallRule], read: &FirewallReader) -> Vec<FirewallRuleStatus> {
    let all_unknown = |reason| {
        rules
            .iter()
            .map(|rule| FirewallRuleStatus {
                kind: rule.kind,
                name: rule.name.clone(),
                state: FirewallRuleState::Unknown { reason },
            })
            .collect()
    };
    let Some(script) = probe_script(rules) else {
        return all_unknown(FirewallUnknownReason::InvalidIdentifier);
    };
    match read(&script) {
        Ok(output) => evaluate(rules, &output),
        Err(reason) => all_unknown(reason),
    }
}

/// Interprets the script's output for `rules`.
pub fn evaluate(rules: &[FirewallRule], output: &str) -> Vec<FirewallRuleStatus> {
    let parsed: Option<Value> = serde_json::from_str(output.trim()).ok();
    rules
        .iter()
        .map(|rule| FirewallRuleStatus {
            kind: rule.kind,
            name: rule.name.clone(),
            state: match parsed.as_ref().and_then(|v| v.get(&rule.name)) {
                None => FirewallRuleState::Unknown {
                    reason: FirewallUnknownReason::UnreadableOutput,
                },
                Some(value) => rule_state(rule, value),
            },
        })
        .collect()
}

fn rule_state(rule: &FirewallRule, value: &Value) -> FirewallRuleState {
    let unknown = |reason| FirewallRuleState::Unknown { reason };
    match value.get("s").and_then(Value::as_str) {
        Some("missing") => FirewallRuleState::Missing,
        Some("error") => unknown(FirewallUnknownReason::QueryFailed),
        Some("present") => match compare(rule, value) {
            Some(mismatches) if mismatches.is_empty() => FirewallRuleState::Present,
            Some(mismatches) => FirewallRuleState::Conflict { mismatches },
            None => unknown(FirewallUnknownReason::UnreadableOutput),
        },
        _ => unknown(FirewallUnknownReason::UnreadableOutput),
    }
}

/// A JSON string array, or a lone string (PowerShell may unwrap a
/// one-element array).
fn string_list(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::String(s) => Some(vec![s.clone()]),
        Value::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

/// Trimmed, blanks dropped, lower-cased, sorted (Banto's comparison).
fn normalized_set(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = values
        .iter()
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
        .collect();
    out.sort();
    out
}

fn is_only(list: &[String], expected: &str) -> bool {
    matches!(list, [only] if only.eq_ignore_ascii_case(expected))
}

/// The fields of `value` that differ from `rule` (`None` when a field is
/// missing from the output). Every value the command sets is compared
/// (ADR-0021 decision 6); paths ignore case (Windows).
fn compare(rule: &FirewallRule, value: &Value) -> Option<Vec<FirewallField>> {
    let text = |key: &str| value.get(key).and_then(Value::as_str);
    let group = text("group")?;
    let enabled = text("enabled")?;
    let direction = text("direction")?;
    let action = text("action")?;
    let protocol = text("protocol")?;
    let profile = text("profile")?;
    let program = text("program")?;
    let local_ports = string_list(value.get("localPort")?)?;
    let remote = string_list(value.get("remoteAddress")?)?;
    // Every scope field must be in the output: one that cannot be read is not
    // verified, so the whole state is unknown, never "ours".
    let scope_values = SCOPE_FIELDS
        .iter()
        .map(|s| Some((s, string_list(value.get(s.key())?)?)))
        .collect::<Option<Vec<_>>>()?;

    let mut mismatches = Vec::new();
    let mut expect = |field, ok: bool| {
        if !ok {
            mismatches.push(field);
        }
    };
    expect(FirewallField::Group, group == rule.group);
    expect(FirewallField::Enabled, enabled.eq_ignore_ascii_case("True"));
    expect(
        FirewallField::Direction,
        direction.eq_ignore_ascii_case(rule.direction),
    );
    expect(
        FirewallField::Action,
        action.eq_ignore_ascii_case(rule.action),
    );
    expect(
        FirewallField::Protocol,
        protocol.eq_ignore_ascii_case(rule.protocol),
    );
    let port = rule
        .local_port
        .map(|p| p.to_string())
        .unwrap_or_else(|| ANY.to_owned());
    expect(FirewallField::LocalPort, is_only(&local_ports, &port));
    // `Profile` reads like "Domain, Private": the same set, nothing more.
    let mut have: Vec<String> = profile
        .split(',')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    have.sort();
    let mut want: Vec<String> = rule
        .profiles
        .iter()
        .map(|p| p.to_ascii_lowercase())
        .collect();
    want.sort();
    expect(FirewallField::Profile, have == want);
    // Without our own path we cannot tell whose rule it is: not ours.
    expect(
        FirewallField::Program,
        rule.program
            .as_deref()
            .is_some_and(|p| p.to_lowercase() == program.to_lowercase()),
    );
    expect(
        FirewallField::RemoteAddress,
        is_only(&remote, rule.remote_address),
    );
    for (scope, have) in scope_values {
        let want: Vec<String> = scope.expected.iter().map(|v| (*v).to_owned()).collect();
        expect(scope.field, normalized_set(&have) == normalized_set(&want));
    }
    mismatches.sort();
    Some(mismatches)
}

/// The platform's read: the in-box Windows PowerShell (by absolute path
/// under the system directory, never `PATH`), the script passed as
/// `-EncodedCommand`, no window, killed at [`FIREWALL_PROBE_TIMEOUT`].
/// Read only; never elevated.
pub fn read_firewall(script: &str) -> Result<String, FirewallUnknownReason> {
    #[cfg(windows)]
    {
        windows_read::run(script, FIREWALL_PROBE_TIMEOUT)
    }
    #[cfg(not(windows))]
    {
        let _ = script;
        Err(FirewallUnknownReason::NotWindows)
    }
}

/// Base64 (standard, padded) of `script` in UTF-16LE, for `-EncodedCommand`.
pub fn encode_command(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(windows)]
mod windows_read {
    use super::{encode_command, FirewallUnknownReason};
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// The most of stdout read (the JSON of two rules is far smaller).
    const MAX_OUTPUT: u64 = 64 * 1024;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn powershell() -> Option<PathBuf> {
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 512];
        // SAFETY: the buffer and its length are valid; the call writes at
        // most `len` characters and returns how many it wrote.
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if len == 0 || len >= buf.len() {
            return None;
        }
        let dir = PathBuf::from(String::from_utf16(&buf[..len]).ok()?);
        Some(dir.join(r"WindowsPowerShell\v1.0\powershell.exe"))
    }

    pub(super) fn run(script: &str, timeout: Duration) -> Result<String, FirewallUnknownReason> {
        let exe = powershell().ok_or(FirewallUnknownReason::LaunchFailed)?;
        let mut child = Command::new(exe)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
            ])
            .arg(encode_command(script))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|_| FirewallUnknownReason::LaunchFailed)?;
        let stdout = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(stdout) = stdout {
                let _ = stdout.take(MAX_OUTPUT).read_to_end(&mut out);
            }
            out
        });
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(FirewallUnknownReason::Timeout);
                }
                Err(_) => {
                    let _ = child.kill();
                    return Err(FirewallUnknownReason::QueryFailed);
                }
            }
        };
        let out = reader
            .join()
            .map_err(|_| FirewallUnknownReason::UnreadableOutput)?;
        if !status.success() {
            return Err(FirewallUnknownReason::QueryFailed);
        }
        String::from_utf8(out).map_err(|_| FirewallUnknownReason::UnreadableOutput)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "dev.tyaro.banto-scada";
    const EXE: &str = r"C:\Program Files\Banto SCADA\banto-scada.exe";

    fn rules() -> Vec<FirewallRule> {
        firewall_rules(ID, Some(EXE)).unwrap()
    }

    /// What the probe reports for a rule exactly as the add command creates it.
    fn present(rule: &FirewallRule) -> Value {
        let mut value = present_core(rule);
        for scope in &SCOPE_FIELDS {
            value[scope.key()] = json!(scope.expected);
        }
        value
    }

    fn present_core(rule: &FirewallRule) -> Value {
        json!({
            "s": "present",
            "group": rule.group,
            "enabled": "True",
            "direction": "Inbound",
            "action": "Allow",
            "profile": "Domain, Private",
            "program": rule.program,
            "protocol": rule.protocol,
            "localPort": [rule.local_port.map(|p| p.to_string()).unwrap_or("Any".into())],
            "remoteAddress": "LocalSubnet",
        })
    }

    #[test]
    fn the_two_rules_are_named_after_the_identifier() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        assert_eq!(tcp.kind, FirewallRuleKind::LanTcp);
        assert_eq!(tcp.name, "dev.tyaro.banto-scada.lan.tcp.program");
        assert_eq!(tcp.group, ID);
        assert_eq!(tcp.protocol, "TCP");
        assert_eq!(tcp.local_port, None);
        assert_eq!(mdns.kind, FirewallRuleKind::Mdns);
        assert_eq!(mdns.name, "dev.tyaro.banto-scada.lan.udp.mdns");
        assert_eq!(mdns.protocol, "UDP");
        assert_eq!(mdns.local_port, Some(5353));
        for rule in [&tcp, &mdns] {
            assert_eq!(rule.direction, "Inbound");
            assert_eq!(rule.action, "Allow");
            assert_eq!(rule.profiles, ["Private", "Domain"]);
            assert_eq!(rule.remote_address, "LocalSubnet");
            assert_eq!(rule.program.as_deref(), Some(EXE));
        }
    }

    #[test]
    fn an_invalid_identifier_names_no_rule() {
        for bad in ["", ".dev", "dev tyaro", "dev'x", "dev;rm", &"a".repeat(256)] {
            assert_eq!(firewall_rules(bad, Some(EXE)), None, "{bad}");
        }
        assert!(is_valid_identifier("a"));
        assert!(is_valid_identifier(&"a".repeat(255)));
    }

    #[test]
    fn a_powershell_literal_doubles_every_single_quote_and_refuses_control_characters() {
        assert_eq!(quote_powershell_literal("abc").as_deref(), Some("'abc'"));
        assert_eq!(
            quote_powershell_literal(r"C:\O'Neil\$(calc)`x.exe").as_deref(),
            Some(r"'C:\O''Neil\$(calc)`x.exe'")
        );
        assert_eq!(
            quote_powershell_literal("a\u{2019}b\u{2018}c").as_deref(),
            Some("'a\u{2019}\u{2019}b\u{2018}\u{2018}c'")
        );
        assert_eq!(quote_powershell_literal("a\nb"), None);
        assert_eq!(quote_powershell_literal("a\u{0085}b"), None);
    }

    #[test]
    fn the_add_command_creates_only_when_the_name_is_free() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        assert_eq!(
            add_command(&tcp).unwrap(),
            "$n = 'dev.tyaro.banto-scada.lan.tcp.program'; if (Get-NetFirewallRule -Name $n -ErrorAction SilentlyContinue) { Write-Warning 'A firewall rule named dev.tyaro.banto-scada.lan.tcp.program already exists, so nothing was changed. Check it with Get-NetFirewallRule -Name ''dev.tyaro.banto-scada.lan.tcp.program'' | Format-List.' } else { New-NetFirewallRule -Name $n -DisplayName 'dev.tyaro.banto-scada LAN (TCP-In, program)' -Group 'dev.tyaro.banto-scada' -Direction Inbound -Action Allow -Program 'C:\\Program Files\\Banto SCADA\\banto-scada.exe' -Protocol TCP -Profile Private,Domain -RemoteAddress LocalSubnet }"
        );
        let udp = add_command(&mdns).unwrap();
        assert!(udp.contains(" -Protocol UDP -LocalPort 5353 -Profile Private,Domain "));
        assert!(!udp.contains('\n'));
    }

    #[test]
    fn the_add_command_quotes_a_path_with_quotes_and_needs_one() {
        let rule = firewall_rule(
            ID,
            Some(r"C:\Users\O'Neil\$(evil)\scada.exe"),
            FirewallRuleKind::Mdns,
        )
        .unwrap();
        assert!(add_command(&rule)
            .unwrap()
            .contains(r" -Program 'C:\Users\O''Neil\$(evil)\scada.exe' "));
        let no_path = firewall_rule(ID, None, FirewallRuleKind::Mdns).unwrap();
        assert_eq!(add_command(&no_path), None);
        let broken = firewall_rule(ID, Some("C:\\a\nb.exe"), FirewallRuleKind::Mdns).unwrap();
        assert_eq!(add_command(&broken), None);
    }

    #[test]
    fn the_remove_command_checks_ownership_at_run_time() {
        let [tcp, _] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        let command = remove_command(&tcp).unwrap();
        assert!(!command.contains('\n'));
        // Reads the rule of the name, refuses none / several / unreadable.
        assert!(command.contains("Get-NetFirewallRule -Name $n"));
        assert!(command.contains("'dev.tyaro.banto-scada.lan.tcp.program'"));
        assert!(command.contains("$found.Count -ne 1"));
        assert!(command.contains("catch"));
        // Every ownership field is checked, with the path quoted.
        assert!(command
            .contains(r"[string]$app.Program -ne 'C:\Program Files\Banto SCADA\banto-scada.exe'"));
        assert!(command.contains("$r.Group -cne 'dev.tyaro.banto-scada'"));
        assert!(command.contains("[string]$r.Direction -ne 'Inbound'"));
        assert!(command.contains("[string]$r.Action -ne 'Allow'"));
        assert!(command.contains("[string]$pf.Protocol -ne 'TCP'"));
        assert!(command.contains("[string]@($pf.LocalPort)[0] -ne 'Any'"));
        assert!(command.contains("-ne 'Domain,Private'"));
        assert!(command.contains("[string]@($af.RemoteAddress)[0] -ne 'LocalSubnet'"));
        assert!(command.contains("[string]$r.Enabled -ne 'True'"));
        // It removes by name only after the checks, and only once.
        assert_eq!(command.matches("Remove-NetFirewallRule").count(), 1);
        assert!(
            command.find("$bad.Count -gt 0").unwrap()
                < command.find("Remove-NetFirewallRule").unwrap()
        );
        // A path with a quote is doubled; without a path ownership is unknown.
        let quoted = firewall_rule(ID, Some(r"C:\it's\a.exe"), FirewallRuleKind::LanTcp).unwrap();
        assert!(remove_command(&quoted)
            .unwrap()
            .contains(r"-ne 'C:\it''s\a.exe'"));
        let no_path = firewall_rule(ID, None, FirewallRuleKind::LanTcp).unwrap();
        assert_eq!(remove_command(&no_path), None);
    }

    #[test]
    fn the_remove_command_checks_the_fields_the_status_compares() {
        // The one list: each field has a check in the command, labelled by its
        // code, and the status comparison reports exactly these fields.
        for rule in rules() {
            let command = remove_command(&rule).unwrap();
            for field in OWNERSHIP_FIELDS {
                let label = serde_json::to_value(field).unwrap();
                assert!(
                    command.contains(&format!("$bad += '{}'", label.as_str().unwrap())),
                    "{field:?}"
                );
            }
            let mut all_wrong = present(&rule);
            all_wrong["group"] = json!("x");
            all_wrong["enabled"] = json!("False");
            all_wrong["direction"] = json!("Outbound");
            all_wrong["action"] = json!("Block");
            all_wrong["protocol"] = json!("ICMPv4");
            all_wrong["localPort"] = json!(["1"]);
            all_wrong["profile"] = json!("Public");
            all_wrong["program"] = json!(r"D:\other.exe");
            all_wrong["remoteAddress"] = json!(["Any"]);
            for scope in &SCOPE_FIELDS {
                all_wrong[scope.key()] = json!(["something-else"]);
            }
            let mut reported = compare(&rule, &all_wrong).unwrap();
            let mut listed = OWNERSHIP_FIELDS.to_vec();
            reported.sort();
            listed.sort();
            assert_eq!(reported, listed);
        }
    }

    #[test]
    fn the_scope_fields_follow_the_values_the_add_command_sets() {
        let scope: Vec<FirewallField> = SCOPE_FIELDS.iter().map(|s| s.field).collect();
        assert_eq!(&OWNERSHIP_FIELDS[9..], scope.as_slice());
        for field in [
            FirewallField::LocalAddress,
            FirewallField::RemotePort,
            FirewallField::InterfaceType,
            FirewallField::Service,
        ] {
            assert!(scope.contains(&field), "{field:?}");
        }
    }

    #[test]
    fn a_scope_field_off_its_default_is_a_conflict_naming_it() {
        // An administrator who changes only one scope field (the listening
        // address, a service, ...) still makes the rule not ours.
        for scope in &SCOPE_FIELDS {
            for rule in rules() {
                let mut value = present(&rule);
                value[scope.key()] = json!(["192.0.2.10", "Spooler"]);
                assert_eq!(
                    compare(&rule, &value),
                    Some(vec![scope.field]),
                    "{:?}",
                    scope.field
                );
                // Blanks, case and order carry no meaning (Banto's rule).
                let mut same = present(&rule);
                same[scope.key()] = json!(scope
                    .expected
                    .iter()
                    .rev()
                    .map(|v| format!(" {} ", v.to_uppercase()))
                    .chain([String::new()])
                    .collect::<Vec<_>>());
                assert_eq!(compare(&rule, &same), Some(vec![]), "{:?}", scope.field);
            }
        }
    }

    #[test]
    fn a_scope_field_that_cannot_be_read_is_unknown_never_ours() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        for scope in &SCOPE_FIELDS {
            let mut t = present(&tcp);
            t.as_object_mut().unwrap().remove(&scope.key());
            let mut m = present(&mdns);
            m[scope.key()] = json!(5);
            let unknown = FirewallRuleState::Unknown {
                reason: FirewallUnknownReason::UnreadableOutput,
            };
            assert_eq!(
                status_of(json!({ tcp.name.clone(): t, mdns.name.clone(): m })),
                [unknown.clone(), unknown],
                "{:?}",
                scope.field
            );
        }
    }

    #[test]
    fn the_remove_command_checks_every_scope_field_against_its_default() {
        let [tcp, _] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        let command = remove_command(&tcp).unwrap();
        // The filters those fields live in are read inside the guarded try.
        for filter in [
            "Get-NetFirewallInterfaceTypeFilter",
            "Get-NetFirewallInterfaceFilter",
            "Get-NetFirewallServiceFilter",
            "Get-NetFirewallSecurityFilter",
        ] {
            assert!(
                command.find(filter).unwrap() < command.find("$bad = @()").unwrap(),
                "{filter}"
            );
        }
        for scope in &SCOPE_FIELDS {
            let label = format!("$bad += '{}'", scope.key());
            let check = command
                .split("; if (")
                .find(|part| part.contains(&label))
                .unwrap_or_else(|| panic!("{:?}", scope.field));
            assert!(
                check.contains(&format!("{}.{}", scope.source, scope.property)),
                "{check}"
            );
            assert!(
                check.contains(&format!("-ne '{}')", scope.expected_normalized())),
                "{check}"
            );
        }
        // The headline case: a changed listening address blocks the removal.
        assert!(command.contains("$af.LocalAddress"));
        assert!(command.contains("$bad += 'localAddress'"));
    }

    #[test]
    fn the_probe_script_names_both_rules_and_changes_nothing() {
        let script = probe_script(&rules()).unwrap();
        assert!(script.contains(
            "@('dev.tyaro.banto-scada.lan.tcp.program', 'dev.tyaro.banto-scada.lan.udp.mdns')"
        ));
        for verb in [
            "New-NetFirewallRule",
            "Set-NetFirewall",
            "Remove-NetFirewall",
            "Enable-",
            "Disable-",
        ] {
            assert!(!script.contains(verb), "{verb}");
        }
        // Every scope field is read, from the filter it lives in.
        assert!(!script.contains("{SCOPE}"));
        for scope in &SCOPE_FIELDS {
            assert!(
                script.contains(&format!(
                    "{} = (S {}.{})",
                    scope.key(),
                    scope.source,
                    scope.property
                )),
                "{:?}",
                scope.field
            );
        }
    }

    #[test]
    fn encode_command_is_base64_of_utf16le() {
        // "ab" = 61 00 62 00 -> YQBiAA==
        assert_eq!(encode_command("ab"), "YQBiAA==");
        // "abc" = 6 bytes -> 8 chars, no padding
        assert_eq!(encode_command("abc"), "YQBiAGMA");
        assert_eq!(encode_command(""), "");
    }

    fn status_of(output: Value) -> Vec<FirewallRuleState> {
        let rules = rules();
        let text = output.to_string();
        firewall_status(&rules, &move |_: &str| Ok(text.clone()))
            .into_iter()
            .map(|s| s.state)
            .collect()
    }

    #[test]
    fn missing_rules_are_missing() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        assert_eq!(
            status_of(
                json!({ tcp.name.clone(): {"s": "missing"}, mdns.name.clone(): {"s": "missing"} })
            ),
            [FirewallRuleState::Missing, FirewallRuleState::Missing]
        );
    }

    #[test]
    fn our_rules_are_present_and_paths_ignore_case() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        let mut t = present(&tcp);
        t["program"] = json!(EXE.to_uppercase());
        // A one-element list may come unwrapped.
        t["localPort"] = json!("Any");
        assert_eq!(
            status_of(json!({ tcp.name.clone(): t, mdns.name.clone(): present(&mdns) })),
            [FirewallRuleState::Present, FirewallRuleState::Present]
        );
    }

    #[test]
    fn a_rule_of_our_name_with_other_values_is_a_conflict() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        let mut t = present(&tcp);
        t["program"] = json!(r"D:\other\banto-scada.exe");
        t["profile"] = json!("Domain, Private, Public");
        t["enabled"] = json!("False");
        let mut m = present(&mdns);
        m["localPort"] = json!(["5353", "5354"]);
        m["remoteAddress"] = json!(["Any"]);
        m["group"] = json!("someone.else");
        m["protocol"] = json!("TCP");
        m["action"] = json!("Block");
        m["direction"] = json!("Outbound");
        assert_eq!(
            status_of(json!({ tcp.name.clone(): t, mdns.name.clone(): m })),
            [
                FirewallRuleState::Conflict {
                    mismatches: vec![
                        FirewallField::Enabled,
                        FirewallField::Profile,
                        FirewallField::Program
                    ]
                },
                FirewallRuleState::Conflict {
                    mismatches: vec![
                        FirewallField::Group,
                        FirewallField::Direction,
                        FirewallField::Action,
                        FirewallField::Protocol,
                        FirewallField::LocalPort,
                        FirewallField::RemoteAddress
                    ]
                },
            ]
        );
        // Only Private is narrower than ours: a conflict too.
        let mut p = present(&mdns);
        p["profile"] = json!("Private");
        assert_eq!(
            status_of(json!({ tcp.name.clone(): present(&tcp), mdns.name.clone(): p }))[1],
            FirewallRuleState::Conflict {
                mismatches: vec![FirewallField::Profile]
            }
        );
    }

    #[test]
    fn without_our_path_a_present_rule_is_not_ours() {
        let rules = firewall_rules(ID, None).unwrap();
        let mut value = present(&rules[1]);
        value["program"] = json!(EXE);
        let text = json!({ rules[1].name.clone(): value, rules[0].name.clone(): {"s": "missing"} })
            .to_string();
        let states = firewall_status(&rules, &move |_: &str| Ok(text.clone()));
        assert_eq!(states[0].state, FirewallRuleState::Missing);
        assert_eq!(
            states[1].state,
            FirewallRuleState::Conflict {
                mismatches: vec![FirewallField::Program]
            }
        );
    }

    #[test]
    fn a_failed_read_is_unknown_never_missing() {
        let [tcp, mdns] = <[FirewallRule; 2]>::try_from(rules()).unwrap();
        let unknown = |reason| FirewallRuleState::Unknown { reason };
        // The read itself failed.
        let rules = rules();
        for reason in [
            FirewallUnknownReason::LaunchFailed,
            FirewallUnknownReason::Timeout,
            FirewallUnknownReason::QueryFailed,
            FirewallUnknownReason::NotWindows,
        ] {
            let states: Vec<_> = firewall_status(&rules, &move |_: &str| Err(reason))
                .into_iter()
                .map(|s| s.state)
                .collect();
            assert_eq!(states, [unknown(reason), unknown(reason)]);
        }
        // An error for one rule, garbage for the other.
        assert_eq!(
            status_of(json!({ tcp.name.clone(): {"s": "error"}, mdns.name.clone(): {"s": "?"} })),
            [
                unknown(FirewallUnknownReason::QueryFailed),
                unknown(FirewallUnknownReason::UnreadableOutput)
            ]
        );
        // A present rule without a field, and output that is not JSON.
        let mut partial = present(&tcp);
        partial.as_object_mut().unwrap().remove("profile");
        assert_eq!(
            status_of(json!({ tcp.name.clone(): partial }))[..],
            [
                unknown(FirewallUnknownReason::UnreadableOutput),
                unknown(FirewallUnknownReason::UnreadableOutput)
            ]
        );
        let text = firewall_status(&rules, &|_: &str| Ok("not json".to_owned()));
        assert!(text
            .iter()
            .all(|s| s.state == unknown(FirewallUnknownReason::UnreadableOutput)));
    }

    #[test]
    fn the_status_serializes_with_codes_only() {
        let status = FirewallRuleStatus {
            kind: FirewallRuleKind::Mdns,
            name: "x.lan.udp.mdns".into(),
            state: FirewallRuleState::Conflict {
                mismatches: vec![FirewallField::LocalPort, FirewallField::RemoteAddress],
            },
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({"kind": "mdns", "name": "x.lan.udp.mdns", "state": "conflict", "mismatches": ["localPort", "remoteAddress"]})
        );
        let unknown = FirewallRuleStatus {
            kind: FirewallRuleKind::LanTcp,
            name: "x".into(),
            state: FirewallRuleState::Unknown {
                reason: FirewallUnknownReason::Timeout,
            },
        };
        assert_eq!(
            serde_json::to_value(&unknown).unwrap(),
            json!({"kind": "lanTcp", "name": "x", "state": "unknown", "reason": "timeout"})
        );
    }

    /// The real read on this PC (Windows only, ignored by default: it starts
    /// PowerShell). Prints the states; changes nothing.
    #[test]
    #[ignore]
    fn read_this_pc() {
        let exe = std::env::current_exe().unwrap();
        let rules = firewall_rules("dev.tyaro.banto-scada", exe.to_str()).unwrap();
        let states = firewall_status(&rules, &read_firewall);
        println!("{}", serde_json::to_string(&states).unwrap());
    }
}
