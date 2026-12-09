//! The kind of each network on Windows (段階 2 D1): the interfaces from the
//! IP Helper (`GetIfTable2`, `GetUnicastIpAddressTable`) and the network
//! category of each from the Network List Manager (COM). Read only: nothing
//! about the networks or the firewall is changed.
//!
//! An interface without a connected network in the Network List Manager
//! (e.g. Hyper-V's Default Switch) is [`NetworkCategory::Unknown`]. An
//! interface without a connector (`ConnectorPresent` false: virtual switches,
//! VPN and tunnel adapters, the WAN miniports) is virtual.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::core::GUID;
use windows::Win32::Networking::NetworkListManager::{
    INetworkConnection, INetworkListManager, NetworkListManager,
    NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED, NLM_NETWORK_CATEGORY_PRIVATE,
    NLM_NETWORK_CATEGORY_PUBLIC,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, GetUnicastIpAddressTable, MIB_IF_TABLE2, MIB_UNICASTIPADDRESS_TABLE,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC};

use crate::advertise::{NetInterface, NetworkCategory, NetworkKinds};

/// `IF_TYPE_SOFTWARE_LOOPBACK`.
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
/// `IfOperStatusUp`.
const IF_OPER_STATUS_UP: i32 = 1;
/// `ConnectorPresent` in `InterfaceAndOperStatusFlags`.
const CONNECTOR_PRESENT: u8 = 1 << 2;

/// [`NetworkKinds`] from the IP Helper and the Network List Manager.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsNetworkKinds;

impl NetworkKinds for WindowsNetworkKinds {
    fn interfaces(&self) -> Result<Vec<NetInterface>, String> {
        let categories = network_categories()?;
        let addrs = unicast_addresses()?;
        interface_rows(&categories, &addrs)
    }
}

fn guid_key(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> u128 {
    GUID {
        data1,
        data2,
        data3,
        data4,
    }
    .to_u128()
}

/// The category of each connected adapter (by its GUID).
fn network_categories() -> Result<HashMap<u128, NetworkCategory>, String> {
    // SAFETY: COM is initialised for this thread and uninitialised after
    // the interfaces are released (they are dropped inside `read`).
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        // RPC_E_CHANGED_MODE: the thread is already in another apartment;
        // COM is usable, but must not be uninitialised here.
        let owned = init.is_ok();
        let read = || -> Result<HashMap<u128, NetworkCategory>, String> {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)
                    .map_err(|e| format!("Network List Manager: {e}"))?;
            let connections = manager
                .GetNetworkConnections()
                .map_err(|e| format!("network connections: {e}"))?;
            let mut out = HashMap::new();
            loop {
                let mut slot: [Option<INetworkConnection>; 1] = [None];
                let mut fetched = 0u32;
                if connections.Next(&mut slot, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(connection) = slot[0].take() else {
                    break;
                };
                let Ok(adapter) = connection.GetAdapterId() else {
                    continue;
                };
                let category = connection
                    .GetNetwork()
                    .and_then(|n| n.GetCategory())
                    .map(|c| match c {
                        NLM_NETWORK_CATEGORY_PRIVATE => NetworkCategory::Private,
                        NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => NetworkCategory::Domain,
                        NLM_NETWORK_CATEGORY_PUBLIC => NetworkCategory::Public,
                        _ => NetworkCategory::Unknown,
                    })
                    .unwrap_or(NetworkCategory::Unknown);
                out.insert(adapter.to_u128(), category);
            }
            Ok(out)
        };
        let result = read();
        if owned {
            CoUninitialize();
        }
        result
    }
}

/// The unicast addresses of each interface (by its index).
fn unicast_addresses() -> Result<HashMap<u32, Vec<(IpAddr, u8)>>, String> {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
    // SAFETY: the table is read within its `NumEntries` and freed once.
    unsafe {
        let code = GetUnicastIpAddressTable(AF_UNSPEC, &mut table);
        if code != 0 || table.is_null() {
            return Err(format!("GetUnicastIpAddressTable failed ({code})"));
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut out: HashMap<u32, Vec<(IpAddr, u8)>> = HashMap::new();
        for row in rows {
            let family = row.Address.si_family;
            let ip = if family == AF_INET {
                let raw = row.Address.Ipv4.sin_addr.S_un.S_addr;
                Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(raw))))
            } else if family == AF_INET6 {
                Some(IpAddr::V6(Ipv6Addr::from(
                    row.Address.Ipv6.sin6_addr.u.Byte,
                )))
            } else {
                None
            };
            if let Some(ip) = ip {
                out.entry(row.InterfaceIndex)
                    .or_default()
                    .push((ip, row.OnLinkPrefixLength));
            }
        }
        FreeMibTable(table as *const _);
        Ok(out)
    }
}

/// The interfaces that are up, with their category and addresses.
fn interface_rows(
    categories: &HashMap<u128, NetworkCategory>,
    addrs: &HashMap<u32, Vec<(IpAddr, u8)>>,
) -> Result<Vec<NetInterface>, String> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: as in `unicast_addresses`.
    unsafe {
        let code = GetIfTable2(&mut table);
        if code != 0 || table.is_null() {
            return Err(format!("GetIfTable2 failed ({code})"));
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut out = Vec::new();
        for row in rows {
            if row.OperStatus != IF_OPER_STATUS_UP {
                continue;
            }
            let Some(list) = addrs.get(&row.InterfaceIndex) else {
                continue;
            };
            let g = row.InterfaceGuid;
            let category = categories
                .get(&guid_key(g.data1, g.data2, g.data3, g.data4))
                .copied()
                .unwrap_or(NetworkCategory::Unknown);
            let alias_len = row.Alias.iter().position(|c| *c == 0).unwrap_or(0);
            out.push(NetInterface {
                index: row.InterfaceIndex,
                name: String::from_utf16_lossy(&row.Alias[..alias_len]),
                category,
                loopback: row.Type == IF_TYPE_SOFTWARE_LOOPBACK,
                virtual_adapter: row.InterfaceAndOperStatusFlags._bitfield & CONNECTOR_PRESENT == 0,
                addrs: list.iter().map(|(ip, _)| *ip).collect(),
                prefix_lens: list.iter().map(|(_, len)| *len).collect(),
            });
        }
        FreeMibTable(table as *const _);
        Ok(out)
    }
}
