//! Which protocols and which lists of names a program finds through its sockets. Each part says its own, and the settings
//! have one list of all, each with a number of its own. The form is that of the public headers (`WSAPROTOCOL_INFOW`).

use dsw_nt::settings::{wide, Settings, BYTES, EXPANDING_TEXT, TEXTS};
use roxmltree::Node;

use super::chosen::below;
use super::network::guid;
use super::says::number;

/// A protocol, as a program asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Protocol {
    name: String,
    /// What it does for its programs, and how it is shown.
    does: u32,
    shown: u32,
    /// Its version, the family of its addresses, how long these are at most and at least, its kind, its number, how many
    /// numbers there are behind that, the order of its bytes, and how long a message is.
    numbers: [u32; 9],
}

/// What a driver has for sockets.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Driver {
    service: String,
    guid: [u8; 16],
    library: String,
    most: u32,
    least: u32,
    /// Which addresses, kinds and protocols go together.
    rows: Vec<[u32; 3]>,
    protocols: Vec<Protocol>,
}

/// Where names are looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Names {
    guid: [u8; 16],
    library: String,
    shown: String,
    kind: u32,
    version: u32,
}

/// What a part, or all of them, have for sockets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sockets {
    drivers: Vec<Driver>,
    names: Vec<Names>,
}

/// A number, or a name that the public headers have for one.
fn word(said: &str) -> Option<u32> {
    let known = match said {
        "NULL" | "BIG_ENDIAN" => 0,
        "LITTLE_ENDIAN" => 1,
        "AF_UNIX" => 1,
        "AF_INET" => 2,
        "AF_INET6" => 23,
        "AF_BTH" => 32,
        "AF_HYPERV" => 34,
        "SOCK_STREAM" => 1,
        "SOCK_DGRAM" => 2,
        "SOCK_RAW" => 3,
        "IPPROTO_TCP" => 6,
        "IPPROTO_UDP" => 17,
        "IPPROTO_RAW" => 255,
        "BTHPROTO_RFCOMM" => 3,
        "BTHPROTO_L2CAP" => 0x100,
        "HV_PROTOCOL_RAW" => 1,
        "PFL_MULTIPLE_PROTO_ENTRIES" => 1,
        "PFL_RECOMMENDED_PROTO_ENTRY" => 2,
        "PFL_HIDDEN" => 4,
        "PFL_MATCHES_PROTOCOL_ZERO" => 8,
        "XP1_CONNECTIONLESS" => 1,
        "XP1_GUARANTEED_DELIVERY" => 2,
        "XP1_GUARANTEED_ORDER" => 4,
        "XP1_MESSAGE_ORIENTED" => 8,
        "XP1_PSEUDO_STREAM" => 0x10,
        "XP1_GRACEFUL_CLOSE" => 0x20,
        "XP1_EXPEDITED_DATA" => 0x40,
        "XP1_CONNECT_DATA" => 0x80,
        "XP1_DISCONNECT_DATA" => 0x100,
        "XP1_SUPPORT_BROADCAST" => 0x200,
        "XP1_SUPPORT_MULTIPOINT" => 0x400,
        "XP1_QOS_SUPPORTED" => 0x2000,
        "XP1_UNI_SEND" => 0x8000,
        "XP1_UNI_RECV" => 0x1_0000,
        "XP1_IFS_HANDLES" => 0x2_0000,
        "XP1_PARTIAL_MESSAGE" => 0x4_0000,
        said => return number(said).and_then(|it| u32::try_from(it).ok()),
    };
    Some(known)
}

fn protocol(node: Node) -> Option<Protocol> {
    let said = |name: &str| word(node.attribute(name)?);
    let all = |name: &'static str| {
        let words = below(node, name).map(|one| word(one.attribute("value")?));
        words.sum::<Option<u32>>()
    };
    Some(Protocol {
        name: node.attribute("protocolName")?.to_owned(),
        does: all("serviceFlag")?,
        shown: all("providerFlag")?,
        numbers: [
            said("version")?,
            said("addressFamily")?,
            said("maxSockAddrLength")?,
            said("minSockAddrLength")?,
            said("socketType")?,
            said("protocol")?,
            said("protocolMaxOffset")?,
            said("byteOrder")?,
            said("messageSize")?,
        ],
    })
}

fn driver(node: Node) -> Option<Driver> {
    let said = |name: &str| node.attribute(name);
    let rows = below(node, "mappingRow").map(|row| {
        let said = |name: &str| word(row.attribute(name)?);
        Some([
            said("addressFamily")?,
            said("socketType")?,
            said("protocol")?,
        ])
    });
    let protocols = below(node, "protocol").map(protocol);
    Some(Driver {
        service: said("TransportService")?.to_owned(),
        guid: guid(said("ProviderGuid")?)?,
        library: said("HelperDllName")?.to_owned(),
        most: word(said("MaxSockAddrLength")?)?,
        least: word(said("MinSockAddrLength")?)?,
        rows: rows.collect::<Option<_>>()?,
        protocols: protocols.collect::<Option<_>>()?,
    })
}

fn names(node: Node) -> Option<Names> {
    let said = |name: &str| node.attribute(name);
    Some(Names {
        guid: guid(said("ProviderId")?)?,
        library: said("LibraryPath")?.to_owned(),
        shown: said("DisplayString")?.to_owned(),
        kind: word(said("SupportedNameSpace")?)?,
        version: word(said("Version")?)?,
    })
}

/// What the part that `root` tells of has for sockets, and how much of it is not understood.
pub fn sockets(root: Node) -> (Sockets, usize) {
    let drivers: Vec<_> = below(root, "WinsockTransportOnlineInstall")
        .map(driver)
        .collect();
    let names: Vec<_> = below(root, "WinsockNameSpaceOnlineInstall")
        .map(names)
        .collect();
    let left = drivers.iter().filter(|one| one.is_none()).count()
        + names.iter().filter(|one| one.is_none()).count();
    let all = Sockets {
        drivers: drivers.into_iter().flatten().collect(),
        names: names.into_iter().flatten().collect(),
    };
    (all, left)
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// The entry of `one` in the list of all, where it has the number `number`: the library that does it, which is the system's
/// own for each of these, and what it is.
fn packed(one: &Protocol, guid: [u8; 16], number: u32) -> Vec<u8> {
    const LIBRARY: &[u8] = br"%SystemRoot%\system32\mswsock.dll";
    const PATH: usize = 260;
    const NAME: usize = 512;
    let mut bytes = LIBRARY.to_vec();
    bytes.resize(PATH, 0);
    bytes.extend(words(&[one.does, 0, 0, 0, one.shown]));
    bytes.extend(guid);
    // It is a protocol by itself, and none of a chain of them.
    bytes.extend(words(&[number, 1, 0, 0, 0, 0, 0, 0, 0]));
    let [version, family, most, least, kind, protocol, behind, order, message] = one.numbers;
    let first = [version, family, most, least, kind, protocol, behind, order];
    // Nothing is said of its security.
    bytes.extend(words(&first));
    bytes.extend(words(&[0, message, 0]));
    // Its name is beside this.
    bytes.resize(bytes.len() + NAME, 0);
    bytes
}

impl Sockets {
    pub fn add(&mut self, other: Sockets) {
        self.drivers.extend(other.drivers);
        self.names.extend(other.names);
    }

    /// Puts all of them into the settings of the system.
    pub fn put(mut self, system: &mut Settings) {
        const SERVICES: &str = r"ControlSet001\Services";
        const FIRST: u32 = 1001;
        /// Of two that do the same, a program gets the first: the one that promises how fast it is comes behind.
        const ORDER: [&str; 5] = ["vmbus", "afunix", "Tcpip6", "Tcpip", "Psched"];
        if self.drivers.is_empty() {
            return;
        }
        let place = |service: &str| {
            let mut all = ORDER.iter();
            let place = all.position(|one| one.eq_ignore_ascii_case(service));
            place.unwrap_or(ORDER.len())
        };
        (self.drivers).sort_by_key(|one| (place(&one.service), one.service.to_lowercase()));
        self.names.sort_by(|one, other| {
            one.library
                .to_lowercase()
                .cmp(&other.library.to_lowercase())
        });

        let all = system.key(&format!(r"{SERVICES}\WinSock2\Parameters"));
        all.text("WinSock_Registry_Version", "2.0");
        all.text("Current_Protocol_Catalog", "Protocol_Catalog9");
        all.text("Current_NameSpace_Catalog", "NameSpace_Catalog5");
        let protocols = (self.drivers.iter())
            .flat_map(|driver| driver.protocols.iter().map(|one| (driver.guid, one)));
        let protocols: Vec<_> = protocols.collect();
        let count = protocols.len() as u32;
        let list = all.key("Protocol_Catalog9");
        for (name, number) in [
            ("Num_Catalog_Entries", count),
            ("Num_Catalog_Entries64", count),
            ("Next_Catalog_Entry_ID", FIRST + count),
            ("Serial_Access_Num", 1),
        ] {
            list.number(name, number);
        }
        // Programs of 32 bits have a list of their own.
        for entries in ["Catalog_Entries", "Catalog_Entries64"] {
            for (index, (guid, one)) in protocols.iter().enumerate() {
                let entry = list.key(&format!(r"{entries}\{:012}", index + 1));
                let packed = packed(one, *guid, FIRST + index as u32);
                entry.set("PackedCatalogItem", BYTES, packed);
                entry.text("ProtocolName", &one.name);
            }
        }
        let count = self.names.len() as u32;
        let list = all.key("NameSpace_Catalog5");
        for name in ["Num_Catalog_Entries", "Num_Catalog_Entries64"] {
            list.number(name, count);
        }
        list.number("Serial_Access_Num", 1);
        for entries in ["Catalog_Entries", "Catalog_Entries64"] {
            for (index, one) in self.names.iter().enumerate() {
                let entry = list.key(&format!(r"{entries}\{:012}", index + 1));
                entry.text("LibraryPath", &one.library);
                entry.text("DisplayString", &one.shown);
                entry.set("ProviderId", BYTES, one.guid.to_vec());
                for (name, number) in [
                    ("SupportedNameSpace", one.kind),
                    ("Enabled", 1),
                    ("Version", one.version),
                    ("StoresServiceClassInfo", 0),
                ] {
                    entry.number(name, number);
                }
                entry.set("ProviderInfo", BYTES, Vec::new());
            }
        }

        let of_all = |all: &[Driver]| {
            let names = all.iter().flat_map(|one| wide(&one.service));
            names.chain([0; 2]).collect::<Vec<u8>>()
        };
        let old = system.key(&format!(r"{SERVICES}\WinSock"));
        old.key("Parameters")
            .set("Transports", TEXTS, of_all(&self.drivers));
        let old = old.key("Setup Migration");
        old.set("Provider List", TEXTS, of_all(&self.drivers));
        for one in &self.drivers {
            let place = old.key(&format!(r"Providers\{}", one.service));
            place.set("WinSock 2.0 Provider ID", BYTES, one.guid.to_vec());
        }
        for one in &self.drivers {
            let key = system.key(&format!(r"{SERVICES}\{}\Parameters\Winsock", one.service));
            key.set("HelperDllName", EXPANDING_TEXT, wide(&one.library));
            key.number("MaxSockAddrLength", one.most);
            key.number("MinSockAddrLength", one.least);
            key.set("ProviderGUID", BYTES, one.guid.to_vec());
            key.number("OfflineCapable", 1);
            const COLUMNS: u32 = 3;
            let mut rows = words(&[one.rows.len() as u32, COLUMNS]);
            rows.extend(one.rows.iter().flat_map(|row| words(row)));
            key.set("Mapping", BYTES, rows);
            for (index, one) in one.protocols.iter().enumerate() {
                let key = key.key(&index.to_string());
                let names = [
                    "Version",
                    "AddressFamily",
                    "MaxSockAddrLength",
                    "MinSockAddrLength",
                    "SocketType",
                    "Protocol",
                    "ProtocolMaxOffset",
                    "ByteOrder",
                    "MessageSize",
                ];
                for (name, number) in names.into_iter().zip(one.numbers) {
                    key.number(name, number);
                }
                // This one has no end of its own.
                let mut name = wide(&one.name);
                name.truncate(name.len() - 2);
                key.set("szProtocol", EXPANDING_TEXT, name);
                key.number("ProviderFlags", one.shown);
                key.number("ServiceFlags", one.does);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::settings::NUMBER;
    use roxmltree::Document;

    #[test]
    fn w_fr1_a_program_finds_the_protocols_of_its_system() {
        let told = r#"<assembly><WinsockTransportOnlineInstall HelperDllName="h.dll" MaxSockAddrLength="16"
                MinSockAddrLength="16" ProviderGuid="{e70f1aa0-ab8b-11cf-8ca3-00805f48a192}" TransportService="Tcpip">
            <mappingRow addressFamily="AF_INET" protocol="IPPROTO_UDP" socketType="SOCK_DGRAM"/>
            <protocol addressFamily="AF_INET" byteOrder="BIG_ENDIAN" maxSockAddrLength="16" messageSize="65527"
                minSockAddrLength="16" protocol="IPPROTO_UDP" protocolMaxOffset="0" protocolName="UDP"
                socketType="SOCK_DGRAM" version="2">
                <providerFlag value="PFL_MATCHES_PROTOCOL_ZERO"/>
                <serviceFlag value="XP1_CONNECTIONLESS"/><serviceFlag value="XP1_MESSAGE_ORIENTED"/>
                <serviceFlag value="XP1_SUPPORT_BROADCAST"/><serviceFlag value="XP1_SUPPORT_MULTIPOINT"/>
                <serviceFlag value="XP1_IFS_HANDLES"/>
            </protocol></WinsockTransportOnlineInstall>
            <WinsockNameSpaceOnlineInstall DisplayString="d" LibraryPath="l"
                ProviderId="{22059d40-7e9e-11cf-ae5a-00aa00a7112b}" SupportedNameSpace="12" Version="0"/>
            <WinsockNameSpaceOnlineInstall DisplayString="d"/></assembly>"#;
        let document = Document::parse(told).unwrap();
        let (all, left) = sockets(document.root_element());
        assert_eq!(left, 1);
        let mut system = Settings::default();
        all.put(&mut system);
        let services = system.at(r"ControlSet001\Services").unwrap();
        let both = services.at(r"WinSock2\Parameters").unwrap();
        let entry = both
            .at(r"Protocol_Catalog9\Catalog_Entries64\000000000001")
            .unwrap();
        let (_, packed) = entry.value("PackedCatalogItem").unwrap();
        assert_eq!(packed.len(), 888);
        // As it is in the maker's image, where only its number is another one.
        let expected = [
            0x20609,
            0,
            0,
            0,
            8,
            0xE70F_1AA0,
            0x11CF_AB8B,
            0x8000_A38C,
            0x92A1_485F,
            1001,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            2,
            2,
            16,
            16,
            2,
            17,
            0,
            0,
            0,
            65527,
            0,
        ];
        assert_eq!(packed[260..376], words(&expected));
        let names = both.at(r"NameSpace_Catalog5").unwrap();
        let count = Some(&(NUMBER, words(&[1])));
        assert_eq!(names.value("Num_Catalog_Entries64"), count);
        assert!(names.at(r"Catalog_Entries\000000000001").is_some());
        let own = services.at(r"Tcpip\Parameters\Winsock").unwrap();
        let rows = (BYTES, words(&[1, 3, 2, 2, 17]));
        assert_eq!(own.value("Mapping"), Some(&rows));
        let name = (EXPANDING_TEXT, wide("UDP")[..6].to_vec());
        assert_eq!(own.at("0").unwrap().value("szProtocol"), Some(&name));
    }
}
