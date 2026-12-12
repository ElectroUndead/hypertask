//! What the machine is, as Windows' Task Manager shows it beside the charts: the processor's name, speed, cores and
//! caches; the memory's speed, slots and form factor; the graphics adapters; the network connection. It doesn't
//! change while the machine runs, so it is read once, on a thread of its own, without administrator rights.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::core::{HSTRING, Interface as _};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};
use windows::Win32::System::SystemInformation::{
    CpuSetInformation, GetLogicalProcessorInformationEx, GetPhysicallyInstalledSystemMemory,
    GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION, GetSystemFirmwareTable, RSMB, RelationAll,
    RelationCache, RelationProcessorCore, RelationProcessorPackage, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hardware {
    pub cpu: Cpu,
    pub memory: Memory,
    pub gpus: Vec<Gpu>,
    pub network: Option<Network>,
    pub disks: Vec<Disk>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    /// Windows' number for it: "Disk 0" in Disk Management and Task Manager.
    pub number: u32,
    pub model: Option<String>,
    /// "SSD", "HDD", "SSD (NVMe)", "Removable"...
    pub kind: Option<String>,
    pub size: Option<u64>,
    /// The drive letters of its volumes.
    pub letters: Vec<char>,
    /// Windows is on it.
    pub system: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cpu {
    pub name: Option<String>,
    pub base_mhz: Option<u32>,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    /// Bytes of L1, L2 and L3 cache, every core's added up, as Task Manager counts them.
    pub caches: [u64; 3],
    /// Hardware virtualization is switched on in the firmware.
    pub virtualization: bool,
    /// Every logical processor with its class, in Windows' order (group, then index).
    pub core_classes: Vec<Core>,
}

/// What a logical processor is on a hybrid chip. A chip whose cores are all alike has only `Performance`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoreClass {
    #[default]
    Performance,
    Efficiency,
    /// The low-power cores some chips have beside the efficiency ones.
    LowPower,
}

/// One logical processor: the same (group, index) pair the `Processor Information` counter names it by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Core {
    pub group: u16,
    pub index: u16,
    pub class: CoreClass,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    /// Installed, bytes (what the modules hold, not what Windows can use).
    pub installed: Option<u64>,
    /// MT/s the modules run at.
    pub speed: Option<u32>,
    pub slots_used: Option<u32>,
    pub slots_total: Option<u32>,
    pub form_factor: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub dedicated: u64,
    pub shared: u64,
    /// The user-mode driver's version, "31.0.24033.1003".
    pub driver: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    /// "Ethernet", "Wi-Fi": the connection's name in Windows.
    pub name: String,
    /// The adapter ("Realtek PCIe GbE Family Controller").
    pub adapter: String,
    pub ipv4: Option<Ipv4Addr>,
    pub ipv6: Option<Ipv6Addr>,
    pub wireless: bool,
    /// Bits per second the link was negotiated at.
    pub link_speed: Option<u64>,
}

pub fn read() -> Hardware {
    Hardware {
        cpu: cpu(),
        memory: memory(),
        gpus: gpus(),
        network: network(),
        disks: disks(),
    }
}

fn cpu() -> Cpu {
    let key = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    let mut c = Cpu {
        name: super::registry::hklm_string(key, "ProcessorNameString").map(|s| s.trim().to_string()),
        base_mhz: super::registry::hklm_dword(key, "~MHz"),
        logical: unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) },
        virtualization: unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool(),
        core_classes: cores(),
        ..Cpu::default()
    };
    let mut len = 0u32;
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut len) };
    if len == 0 {
        return c;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    if unsafe { GetLogicalProcessorInformationEx(RelationAll, Some(buf.as_mut_ptr().cast()), &mut len) }.is_err() {
        return c;
    }
    let bytes = len as usize;
    let mut offset = 0usize;
    // records of their own size each; every one is checked to lie inside what Windows wrote
    while offset + size_of::<u32>() * 2 <= bytes {
        let rec = unsafe { &*(buf.as_ptr().cast::<u8>().add(offset).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()) };
        let size = rec.Size as usize;
        if size == 0 || offset + size > bytes {
            break;
        }
        match rec.Relationship {
            r if r == RelationProcessorCore => c.cores += 1,
            r if r == RelationProcessorPackage => c.sockets += 1,
            r if r == RelationCache => {
                let cache = unsafe { rec.Anonymous.Cache };
                if (1..=3).contains(&cache.Level) {
                    c.caches[cache.Level as usize - 1] += cache.CacheSize as u64;
                }
            }
            _ => {}
        }
        offset += size;
    }
    c
}

/// Windows' efficiency class of each logical processor (`GetSystemCpuSetInformation`; a higher number is a faster,
/// hungrier core), as (group, index, class). Empty where the call fails: the cores are then drawn without a class.
fn cpu_sets() -> Vec<(u16, u8, u8)> {
    let mut len = 0u32;
    let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut len, None, None) };
    if len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<SYSTEM_CPU_SET_INFORMATION>();
    if !unsafe { GetSystemCpuSetInformation(Some(info), len, &mut len, None, None) }.as_bool() {
        return Vec::new();
    }
    let bytes = (len as usize).min(buf.len() * 8);
    let base = buf.as_ptr().cast::<u8>();
    let (mut offset, mut out) = (0usize, Vec::new());
    // records of their own size each; every one is checked to lie inside what Windows wrote
    while offset + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes {
        let rec = unsafe { std::ptr::read_unaligned(base.add(offset).cast::<SYSTEM_CPU_SET_INFORMATION>()) };
        let size = rec.Size as usize;
        if size < size_of::<SYSTEM_CPU_SET_INFORMATION>() || offset + size > bytes {
            break;
        }
        if rec.Type == CpuSetInformation {
            let c = unsafe { rec.Anonymous.CpuSet };
            out.push((c.Group, c.LogicalProcessorIndex, c.EfficiencyClass));
        }
        offset += size;
    }
    out
}

/// Names each class by rank. One class on the whole chip is a chip of alike cores: all `Performance`. With two, the
/// lower is `Efficiency`; with three or more, the lowest is `LowPower` and the ones between are `Efficiency`.
pub fn classify(classes: &[u8]) -> Vec<CoreClass> {
    let mut ranks: Vec<u8> = classes.to_vec();
    ranks.sort_unstable();
    ranks.dedup();
    classes
        .iter()
        .map(|c| match ranks.iter().position(|r| r == c) {
            Some(i) if i + 1 == ranks.len() => CoreClass::Performance,
            Some(0) if ranks.len() >= 3 => CoreClass::LowPower,
            Some(_) => CoreClass::Efficiency,
            None => CoreClass::Performance,
        })
        .collect()
}

/// How many logical processors there are of each class: (performance, efficiency, low-power).
pub fn class_counts(cores: &[Core]) -> (usize, usize, usize) {
    let count = |class| cores.iter().filter(|c| c.class == class).count();
    (count(CoreClass::Performance), count(CoreClass::Efficiency), count(CoreClass::LowPower))
}

fn cores() -> Vec<Core> {
    let sets = cpu_sets();
    let classes = classify(&sets.iter().map(|s| s.2).collect::<Vec<_>>());
    let mut v: Vec<Core> = sets
        .iter()
        .zip(classes)
        .map(|(&(group, index, _), class)| Core { group, index: index as u16, class })
        .collect();
    v.sort_by_key(|c| (c.group, c.index));
    v
}

fn memory() -> Memory {
    let mut kb = 0u64;
    let installed = unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) }.ok().map(|_| kb * 1024);
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    let mut m = Memory {
        installed,
        ..Memory::default()
    };
    if size == 0 {
        return m;
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buf)) } as usize;
    // RawSMBIOSData: 8 bytes of header, then the structures
    if got > 8 {
        let table = parse_memory_devices(&buf[8..got.min(buf.len())]);
        m.speed = table.speed;
        m.slots_used = Some(table.used);
        m.slots_total = table.total.or(Some(table.devices)).filter(|&t| t > 0);
        m.form_factor = table.form_factor;
    }
    m
}

#[derive(Debug, Default, PartialEq)]
struct MemoryTable {
    devices: u32,
    used: u32,
    total: Option<u32>,
    speed: Option<u32>,
    form_factor: Option<&'static str>,
}

/// SMBIOS type 16 (the memory array: how many slots) and type 17 (each slot: what is in it). Every read is
/// bounds-checked: a firmware table is whatever the board's maker wrote.
fn parse_memory_devices(data: &[u8]) -> MemoryTable {
    let u16_at = |s: &[u8], at: usize| s.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let mut t = MemoryTable::default();
    let mut i = 0usize;
    while i + 4 <= data.len() {
        let (kind, len) = (data[i], data[i + 1] as usize);
        if len < 4 || i + len > data.len() {
            break;
        }
        let s = &data[i..i + len];
        match kind {
            // physical memory array used as system memory (Use = 3)
            16 if s.get(5) == Some(&3) => {
                if let Some(n) = u16_at(s, 0x0D) {
                    *t.total.get_or_insert(0) += n as u32;
                }
            }
            17 => {
                t.devices += 1;
                let size = u16_at(s, 0x0C).unwrap_or(0);
                if size != 0 && size != 0xFFFF {
                    t.used += 1;
                    t.form_factor = t.form_factor.or(match s.get(0x0E) {
                        Some(0x09) => Some("DIMM"),
                        Some(0x0D) => Some("SODIMM"),
                        Some(0x0B) => Some("Row of chips"),
                        _ => None,
                    });
                    // the configured speed (what the modules run at), else their rated one
                    let speed = u16_at(s, 0x20).filter(|&v| v != 0 && v != 0xFFFF).or(u16_at(s, 0x15));
                    if let Some(v) = speed.filter(|&v| v != 0 && v != 0xFFFF) {
                        t.speed = Some(t.speed.map_or(v as u32, |cur: u32| cur.min(v as u32)));
                    }
                }
            }
            127 => break, // end of table
            _ => {}
        }
        // the formatted part is followed by its strings, ended by two zero bytes
        let mut j = i + len;
        while j + 1 < data.len() && !(data[j] == 0 && data[j + 1] == 0) {
            j += 1;
        }
        i = j + 2;
    }
    t
}

fn gpus() -> Vec<Gpu> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut out: Vec<Gpu> = Vec::new();
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        // the Basic Render Driver is software, not a graphics card
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_string();
        // one card is listed once per output it drives
        if !out.iter().any(|g| g.name == name) {
            // the user-mode driver's version, packed as four 16-bit parts
            let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok().map(|v| {
                let v = v as u64;
                format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xFFFF, (v >> 16) & 0xFFFF, v & 0xFFFF)
            });
            out.push(Gpu {
                name,
                dedicated: desc.DedicatedVideoMemory as u64,
                shared: desc.SharedSystemMemory as u64,
                driver,
            });
        }
    }
    out
}

/// The connection the machine reaches the network through: an adapter that is up and has a gateway, a wired or
/// wireless one before a tunnel (a VPN's adapter also has a gateway, but it is not the machine's own connection).
fn network() -> Option<Network> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut len = 16 * 1024u32;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0u64; (len as usize).div_ceil(8)];
        let r = unsafe {
            GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr().cast()), &mut len)
        };
        match r {
            0 => break,
            111 => continue, // ERROR_BUFFER_OVERFLOW: `len` now says how much
            _ => return None,
        }
    }
    // IF_TYPE_ETHERNET_CSMACD and IF_TYPE_IEEE80211
    const PHYSICAL: [u32; 2] = [6, 71];
    let mut best: Option<(bool, Network)> = None;
    let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !cur.is_null() {
        let a = unsafe { &*cur };
        cur = a.Next;
        if a.OperStatus != IfOperStatusUp || a.FirstGatewayAddress.is_null() {
            continue;
        }
        let physical = PHYSICAL.contains(&a.IfType);
        if best.as_ref().is_some_and(|(p, _)| *p || !physical) {
            continue;
        }
        let mut net = Network {
            name: unsafe { a.FriendlyName.to_string() }.unwrap_or_default(),
            adapter: unsafe { a.Description.to_string() }.unwrap_or_default(),
            wireless: a.IfType == 71,
            // u64::MAX means unknown
            link_speed: (a.TransmitLinkSpeed != 0 && a.TransmitLinkSpeed != u64::MAX).then_some(a.TransmitLinkSpeed),
            ..Network::default()
        };
        let mut addr = a.FirstUnicastAddress;
        while !addr.is_null() {
            let u = unsafe { &*addr };
            addr = u.Next;
            match ip_of(u.Address.lpSockaddr) {
                Some(IpAddr::V4(v4)) => net.ipv4 = net.ipv4.or(Some(v4)),
                // a link-local address (fe80::) is not the one Task Manager shows when there is another
                Some(IpAddr::V6(v6)) if net.ipv6.is_none_or(|cur| cur.is_unicast_link_local()) => net.ipv6 = Some(v6),
                _ => {}
            }
        }
        best = Some((physical, net));
    }
    best.map(|(_, n)| n)
}

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

/// A device opened for queries only (no read or write right): enough for the IOCTLs here, and allowed unelevated.
struct Device(HANDLE);

impl Device {
    fn open(path: &str) -> Option<Device> {
        unsafe {
            CreateFileW(
                &HSTRING::from(path),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()
        .map(Device)
    }

    /// One IOCTL; the bytes it wrote.
    fn ioctl(&self, code: u32, input: &[u8], out_len: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; out_len];
        let mut got = 0u32;
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                (!input.is_empty()).then_some(input.as_ptr().cast()),
                input.len() as u32,
                Some(out.as_mut_ptr().cast()),
                out.len() as u32,
                Some(&mut got),
                None,
            )
        }
        .ok()?;
        out.truncate(got as usize);
        Some(out)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// A zero-terminated ASCII string at an offset the descriptor gives (0: none).
fn ascii_at(b: &[u8], offset: u32) -> Option<String> {
    let rest = b.get(offset as usize..).filter(|_| offset != 0)?;
    let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
    let s = String::from_utf8_lossy(&rest[..end]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// STORAGE_PROPERTY_QUERY for a property id, standard query.
fn property_query(id: u32) -> [u8; 12] {
    let mut q = [0u8; 12];
    q[..4].copy_from_slice(&id.to_le_bytes());
    q
}

/// The model from a STORAGE_DEVICE_DESCRIPTOR: the product id, after the vendor when the product doesn't start with
/// it ("Samsung SSD 980 1TB"; ATA disks leave the vendor empty).
fn model_of(d: &[u8]) -> Option<String> {
    let vendor = ascii_at(d, u32_at(d, 12)?);
    let product = ascii_at(d, u32_at(d, 16)?)?;
    Some(match vendor {
        Some(v) if !product.to_lowercase().starts_with(&v.to_lowercase()) => format!("{v} {product}"),
        _ => product,
    })
}

/// Solid state or spinning, and the bus when it says more (NVMe, USB), as Task Manager writes it.
fn kind_of(bus: u32, seek_penalty: Option<bool>, removable: bool) -> Option<String> {
    let base = match seek_penalty {
        Some(false) => "SSD",
        Some(true) => "HDD",
        None if removable => return Some("Removable".into()),
        None => return None,
    };
    Some(match bus {
        17 => format!("{base} (NVMe)"),
        7 => format!("{base} (USB)"),
        _ => base.to_string(),
    })
}

fn disks() -> Vec<Disk> {
    let system_letter = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).map(|c| c.to_ascii_uppercase());
    // which disk each drive letter's volume lies on
    let mut letters: Vec<(char, Vec<u32>)> = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        // DRIVE_REMOVABLE 2, DRIVE_FIXED 3: not network or optical drives
        let t = unsafe { GetDriveTypeW(&HSTRING::from(format!("{letter}:\\"))) };
        if t != 2 && t != 3 {
            continue;
        }
        let Some(vol) = Device::open(&format!(r"\\.\{letter}:")) else {
            continue;
        };
        // VOLUME_DISK_EXTENTS: a count, then 24-byte extents whose first field is the disk number
        if let Some(b) = vol.ioctl(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 8 + 24 * 8) {
            let n = u32_at(&b, 0).unwrap_or(0) as usize;
            let numbers = (0..n.min(8)).filter_map(|e| u32_at(&b, 8 + e * 24)).collect();
            letters.push((letter, numbers));
        }
    }
    let mut out = Vec::new();
    let mut misses = 0;
    for number in 0..64u32 {
        let Some(dev) = Device::open(&format!(r"\\.\PhysicalDrive{number}")) else {
            // numbers can have gaps (a disk taken out); stop after a run of empty ones
            misses += 1;
            if misses > 8 {
                break;
            }
            continue;
        };
        misses = 0;
        let desc = dev.ioctl(IOCTL_STORAGE_QUERY_PROPERTY, &property_query(0), 1024);
        let seek = dev
            .ioctl(IOCTL_STORAGE_QUERY_PROPERTY, &property_query(7), 12)
            .and_then(|b| b.get(8).map(|&v| v != 0));
        let size = dev.ioctl(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256).and_then(|b| u64_at(&b, 24));
        let (model, bus, removable) = match &desc {
            // STORAGE_DEVICE_DESCRIPTOR: RemovableMedia at 10, BusType at 28
            Some(d) => (model_of(d), u32_at(d, 28).unwrap_or(0), d.get(10).is_some_and(|&r| r != 0)),
            None => (None, 0, false),
        };
        let mut on_it: Vec<char> = letters.iter().filter(|(_, n)| n.contains(&number)).map(|(l, _)| *l).collect();
        on_it.sort_unstable();
        out.push(Disk {
            number,
            model,
            kind: kind_of(bus, seek, removable),
            size: size.filter(|&s| s > 0),
            system: system_letter.is_some_and(|s| on_it.contains(&s)),
            letters: on_it,
        });
    }
    out
}

fn ip_of(sa: *const SOCKADDR) -> Option<IpAddr> {
    if sa.is_null() {
        return None;
    }
    unsafe {
        match (*sa).sa_family {
            f if f == AF_INET => {
                let v4 = &*sa.cast::<SOCKADDR_IN>();
                Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(v4.sin_addr.S_un.S_addr))))
            }
            f if f == AF_INET6 => {
                let v6 = &*sa.cast::<SOCKADDR_IN6>();
                Some(IpAddr::V6(Ipv6Addr::from(v6.sin6_addr.u.Byte)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_kinds_read_as_task_manager_writes_them() {
        assert_eq!(kind_of(17, Some(false), false).as_deref(), Some("SSD (NVMe)"));
        assert_eq!(kind_of(11, Some(true), false).as_deref(), Some("HDD"));
        assert_eq!(kind_of(7, None, true).as_deref(), Some("Removable"));
        assert_eq!(kind_of(11, None, false), None);
        // a descriptor: vendor at 40, product at 48
        let mut d = vec![0u8; 64];
        d[12..16].copy_from_slice(&40u32.to_le_bytes());
        d[16..20].copy_from_slice(&48u32.to_le_bytes());
        d[40..47].copy_from_slice(b"Samsung");
        d[48..55].copy_from_slice(b"SSD 980");
        assert_eq!(model_of(&d).as_deref(), Some("Samsung SSD 980"));
        d[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(model_of(&d).as_deref(), Some("SSD 980"));
    }

    #[test]
    fn classes_are_named_by_rank() {
        use CoreClass::*;
        assert_eq!(classify(&[]), vec![]);
        // a chip of alike cores is not "efficiency" cores
        assert_eq!(classify(&[0, 0, 0, 0]), vec![Performance; 4]);
        assert_eq!(classify(&[1, 1, 0, 0, 1]), vec![Performance, Performance, Efficiency, Efficiency, Performance]);
        // three classes: the lowest are the low-power cores
        assert_eq!(classify(&[2, 1, 0, 2]), vec![Performance, Efficiency, LowPower, Performance]);
        // only the order counts, not the numbers
        assert_eq!(classify(&[5, 9]), vec![Efficiency, Performance]);
    }

    #[test]
    fn classes_are_counted() {
        let core = |index, class| Core { group: 0, index, class };
        let v = [core(0, CoreClass::Performance), core(1, CoreClass::Efficiency), core(2, CoreClass::Efficiency)];
        assert_eq!(class_counts(&v), (1, 2, 0));
        assert_eq!(class_counts(&[]), (0, 0, 0));
    }

    #[test]
    fn every_logical_processor_has_a_class() {
        let c = cores();
        assert_eq!(c.len() as u32, unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) });
        assert!(c.windows(2).all(|w| (w[0].group, w[0].index) < (w[1].group, w[1].index)));
    }

    #[test]
    fn this_machine_is_described() {
        let h = read();
        assert!(h.disks.iter().any(|d| d.system && d.size.is_some()), "{:?}", h.disks);
        assert!(h.cpu.name.as_deref().is_some_and(|n| !n.is_empty()));
        assert!(h.cpu.cores >= 1 && h.cpu.logical >= h.cpu.cores && h.cpu.sockets >= 1);
        assert!(h.cpu.caches[1] > 0, "an L2 cache");
        assert!(h.memory.installed.is_some_and(|b| b > 1 << 30));
    }

    /// A type 16 array with 4 slots, one filled SODIMM slot at 3200 MT/s configured, one empty slot, end of table.
    #[test]
    fn memory_slots_speed_and_form_factor() {
        let mut t = Vec::new();
        // type 16, length 0x17: Use (offset 5) = 3, number of devices (0x0D) = 4
        let mut a = vec![16u8, 0x17, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0];
        a.extend_from_slice(&4u16.to_le_bytes());
        a.resize(0x17, 0);
        t.extend(&a);
        t.extend([0, 0]);
        let slot = |size: u16| {
            let mut s = vec![0u8; 0x22];
            s[0] = 17;
            s[1] = 0x22;
            s[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
            s[0x0E] = 0x0D;
            s[0x15..0x17].copy_from_slice(&3600u16.to_le_bytes());
            s[0x20..0x22].copy_from_slice(&3200u16.to_le_bytes());
            s
        };
        t.extend(slot(8192));
        t.extend(b"BANK 0\0\0");
        t.extend(slot(0));
        t.extend([0, 0]);
        t.extend([127, 4, 0, 0, 0, 0]);
        let m = parse_memory_devices(&t);
        assert_eq!(
            m,
            MemoryTable {
                devices: 2,
                used: 1,
                total: Some(4),
                speed: Some(3200),
                form_factor: Some("SODIMM"),
            }
        );
        assert_eq!(parse_memory_devices(&[17, 200, 0]), MemoryTable::default());
    }
}

#[cfg(test)]
mod diag {
    #[test]
    #[ignore = "diagnostic: prints this machine"]
    fn print() {
        println!("{:#?}", super::read());
    }
}
