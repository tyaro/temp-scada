/**
 * 段階 2 D3: the wire shapes of `server_firewall_info` /
 * `server_firewall_status` (`src-tauri/src/firewall.rs`) for the mock hosts.
 * The commands are what the Rust side builds (`scada_server::firewall`).
 */
const ID = "dev.tyaro.banto-scada";
const EXE = "C:\\Program Files\\Banto SCADA\\banto-scada.exe";

export const TCP_ADD = `$n = '${ID}.lan.tcp.program'; if (Get-NetFirewallRule -Name $n -ErrorAction SilentlyContinue) { Write-Warning 'exists' } else { New-NetFirewallRule -Name $n -DisplayName '${ID} LAN (TCP-In, program)' -Group '${ID}' -Direction Inbound -Action Allow -Program '${EXE}' -Protocol TCP -Profile Private,Domain -RemoteAddress LocalSubnet }`;
export const TCP_REMOVE = `Get-NetFirewallRule -Name '${ID}.lan.tcp.program' -ErrorAction SilentlyContinue | Where-Object { $_.Group -eq '${ID}' } | Remove-NetFirewallRule`;
export const MDNS_ADD = `$n = '${ID}.lan.udp.mdns'; if (Get-NetFirewallRule -Name $n -ErrorAction SilentlyContinue) { Write-Warning 'exists' } else { New-NetFirewallRule -Name $n -DisplayName '${ID} LAN mDNS (UDP-In 5353)' -Group '${ID}' -Direction Inbound -Action Allow -Program '${EXE}' -Protocol UDP -LocalPort 5353 -Profile Private,Domain -RemoteAddress LocalSubnet }`;
export const MDNS_REMOVE = `Get-NetFirewallRule -Name '${ID}.lan.udp.mdns' -ErrorAction SilentlyContinue | Where-Object { $_.Group -eq '${ID}' } | Remove-NetFirewallRule`;

const common = {
  group: ID,
  direction: "Inbound",
  action: "Allow",
  profiles: ["Private", "Domain"],
  remoteAddress: "LocalSubnet",
  program: EXE,
};

export const FIREWALL_INFO = {
  windows: true,
  identifier: ID,
  executablePath: EXE,
  rules: [
    {
      ...common,
      kind: "lanTcp",
      name: `${ID}.lan.tcp.program`,
      displayName: `${ID} LAN (TCP-In, program)`,
      protocol: "TCP",
      localPort: null,
      addCommand: TCP_ADD,
      removeCommand: TCP_REMOVE,
    },
    {
      ...common,
      kind: "mdns",
      name: `${ID}.lan.udp.mdns`,
      displayName: `${ID} LAN mDNS (UDP-In 5353)`,
      protocol: "UDP",
      localPort: 5353,
      addCommand: MDNS_ADD,
      removeCommand: MDNS_REMOVE,
    },
  ],
};

export const missingStatus = () => [
  { kind: "lanTcp", name: `${ID}.lan.tcp.program`, state: "missing" },
  { kind: "mdns", name: `${ID}.lan.udp.mdns`, state: "missing" },
];
