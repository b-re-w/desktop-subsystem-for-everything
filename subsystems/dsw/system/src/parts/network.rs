//! What the network of a system is made of: protocols, filters, clients and services, as the parts tell of them. The
//! system's network begins with what is known of them in its settings, and a filter's driver does not go on without.
//!
//! The parts say all of it by names. Where each is in the settings was found by comparing the 29 of the maker's image
//! with what its parts say: every one of these has the same place in all.

use dsw_nt::settings::{wide, Settings, BYTES, NUMBER, TEXT};
use roxmltree::Node;
use sha1::{Digest, Sha1};

use super::chosen::below;

/// The kinds of what is kept of one, as devices' properties have them, and what marks them as such.
const PROPERTY: u32 = 0xFFFF_0000;
const A_NUMBER: u32 = 0x07;
const A_GUID: u32 = 0x0D;
const YES_OR_NO: u32 = 0x11;
const A_TEXT: u32 = 0x12;
const A_TEXT_ELSEWHERE: u32 = 0x19;
const SOME_GUIDS: u32 = 0x100D;
const SOME_TEXTS: u32 = 0x2012;

/// What of the network a part has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    list: &'static str,
    class: &'static str,
    guid: [u8; 16],
    /// What others bind to it by. A filter has none.
    bind_name: Option<String>,
    properties: Vec<(u32, u32, u32, Vec<u8>)>,
    /// What the kernel reads of it.
    kernel: Vec<(&'static str, u32, Vec<u8>)>,
    /// The same once more, for programs that know no other place: for itself, its driver, and what it binds to.
    of_old: [Vec<(&'static str, u32, Vec<u8>)>; 3],
}

pub(super) fn guid(text: &str) -> Option<[u8; 16]> {
    let digits: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    let number = u128::from_str_radix(&digits, 16)
        .ok()
        .filter(|_| digits.len() == 32)?;
    let mut bytes = number.to_be_bytes();
    // The first three numbers are kept the other way round.
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    Some(bytes)
}

fn spelled(guid: [u8; 16]) -> String {
    let [a, b, c, d, e, f, g, h, rest @ ..] = guid;
    let first = u32::from_le_bytes([a, b, c, d]);
    let [second, third] = [[e, f], [g, h]].map(u16::from_le_bytes);
    let rest: String = rest.iter().map(|byte| format!("{byte:02X}")).collect();
    let (fourth, last) = rest.split_at(4);
    format!("{{{first:08X}-{second:04X}-{third:04X}-{fourth}-{last}}}")
}

/// The number of one that is only known by its name. The system looks for it in a list by the name. As in the maker's image
/// the end of the name is in it, the last letter first, and behind that what tells it from others.
fn named(name: &str) -> [u8; 16] {
    let name = name.to_uppercase();
    let mut guid = [0; 16];
    let letters = name.bytes().rev().take(8);
    guid.iter_mut()
        .zip(letters)
        .for_each(|(into, letter)| *into = letter);
    guid[8..].copy_from_slice(&Sha1::digest(name.as_bytes())[..8]);
    guid
}

fn number(text: &str) -> Option<u32> {
    match text.strip_prefix("0x") {
        Some(digits) => u32::from_str_radix(digits, 16).ok(),
        None => text.parse().ok(),
    }
}

fn list(texts: &[&str]) -> Vec<u8> {
    let all = texts.iter().flat_map(|text| wide(text));
    all.chain([0; 2]).collect()
}

/// The place of a property that a part has by its name: which list of them, and the number in it.
fn place(name: &str) -> Option<(u32, u32)> {
    Some(match name.strip_prefix("NETSETUPPKEY_")? {
        "Driver_NtServiceName" => (0xF1F0, 0x0A),
        "Driver_NtServicesToAutoStartWhenBound" => (0xF1F0, 0x0C),
        "Driver_NtServicesToDemandStartWhenUnbound" => (0xF1F0, 0x0E),
        "Driver_ReasonIsCriticalToBind" => (0xF1F0, 0x1E),
        "Driver_UXLegacyVanMediaManagerToEnableWhenBound" => (0xF1F0, 0x52),
        "Bind_CanBindToBootNetworkInterface" => (0xF1F1, 0x2A),
        "ProtocolDriver_SkipLinkageKeyGeneration" => (0xF1F5, 0x1A),
        "FilterDriver_SkipNdisAdaptersKeyGeneration" => (0xF1F7, 0x1A),
        "MUX_ProviderOfMuxType" => (0xF1F8, 0x14),
        "MUX_ProtocolEdgeOfMuxType" => (0xF1F8, 0x16),
        "MUX_AllowBindBelowMuxDriver" => (0xF1F8, 0x20),
        "INF_Name" => (0xF200, 0x02),
        "INF_Section" => (0xF200, 0x04),
        "INF_Characteristics" => (0xF200, 0x06),
        "NetCfg_NotifyObjectClsid" => (0xF208, 0x3E),
        "NetCfg_NotifyObjectMask" => (0xF208, 0x40),
        _ => return None,
    })
}

/// What the property `node` holds, with its kind.
fn value(node: Node) -> Option<(u32, Vec<u8>)> {
    let said = node.attribute("value").unwrap_or_default();
    let parts: Vec<&str> = said.split_whitespace().collect();
    Some(match node.attribute("type")? {
        "string" => (A_TEXT, wide(said)),
        "uint32" => (A_NUMBER, number(said)?.to_le_bytes().to_vec()),
        "boolean" => (YES_OR_NO, vec![u8::from(said == "true")]),
        "guid" => (A_GUID, guid(said)?.to_vec()),
        "stringList" => (SOME_TEXTS, list(&parts)),
        "guidArray" => {
            let guids: Option<Vec<_>> = parts.iter().map(|part| guid(part)).collect();
            (SOME_GUIDS, guids?.concat())
        }
        _ => return None,
    })
}

fn component(node: Node) -> Option<Component> {
    let said = |name: &str| node.attribute(name);
    let is = |name: &str| said(name) == Some("true");
    let (list_of_it, class) = match node.tag_name().name() {
        "protocolDriver" => ("Protocols", "4d36e975"),
        "filterDriver" => ("Filters", "4d36e974"),
        "serviceDriver" => ("Services", "4d36e974"),
        "clientDriver" => ("Clients", "4d36e973"),
        _ => return None,
    };
    let is_filter = list_of_it == "Filters";
    let bind_name = said("bindName").map(str::to_owned);
    let guid = match &bind_name {
        Some(name) => named(name),
        None => guid(said("bindGuid")?)?,
    };
    let binds = |to: &str| -> Vec<&str> {
        let all = below(node, "bind").filter(|one| one.attribute("ruleType") == Some(to));
        all.filter_map(|one| one.attribute("keyword")).collect()
    };
    let (upper, lower, bottom) = (binds("upper"), binds("lower"), binds("bottom"));

    let yes = || (YES_OR_NO, vec![1]);
    let mut properties = vec![
        // It is installed.
        (0xF1EF, 0x14, (A_NUMBER, vec![1, 0, 0, 0])),
        (0xF1F0, 0x02, (A_TEXT, wide(said("identifier")?))),
        (0xF1F0, 0x5A, yes()),
    ];
    let name = said("displayName").unwrap_or_default();
    properties.push((0xF1F0, 0x06, (A_TEXT_ELSEWHERE, wide(name))));
    if let Some(name) = &bind_name {
        properties.push((0xF1F0, 0x04, (A_TEXT, wide(name))));
    }
    let about = said("displayDescription");
    if let Some(about) = about {
        properties.push((0xF1F0, 0x08, (A_TEXT_ELSEWHERE, wide(about))));
    }
    for (name, number) in [("hidden", 0x14), ("nonUserRemovable", 0x16)] {
        if is(name) {
            properties.push((0xF1F0, number, yes()));
        }
    }
    for (all, number) in [(&upper, 0x02), (&lower, 0x04), (&bottom, 0x06)] {
        if !all.is_empty() {
            properties.push((0xF1F1, number, (SOME_TEXTS, list(all))));
        }
    }
    let one = || (NUMBER, vec![1, 0, 0, 0]);
    let mut kernel: Vec<(&'static str, (u32, Vec<u8>))> = Vec::new();
    if is_filter {
        let class = said("filterClass")?;
        properties.push((0xF1F7, 0x02, (A_GUID, guid.to_vec())));
        properties.push((0xF1F7, 0x04, (A_TEXT, wide(class))));
        kernel.push(("FilterClass", (TEXT, wide(class))));
        for (is_so, number, name) in [
            (!is("mandatory"), 0x06, "Optional"),
            (said("type") == Some("monitoring"), 0x08, "Monitoring"),
            (is("unbindOnAttach"), 0x14, "UnbindOnAttach"),
            (is("unbindOnDetach"), 0x16, "UnbindOnDetach"),
            (is("noStartAtBoot"), 0x18, "NoStartAtBoot"),
        ] {
            if is_so {
                properties.push((0xF1F7, number, yes()));
                kernel.push((name, one()));
            }
        }
    } else if is("noStartAtBoot") {
        properties.push((0xF1F5, 0x02, yes()));
        kernel.push(("NoStartAtBoot", one()));
    }
    // When it was installed: the same for all in the maker's image, 5 December 2013 as a time in its parts.
    let when: Vec<u8> = [2013u16, 12, 4, 5, 0, 0, 0, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let text = |text: &str| (TEXT, wide(text));
    let mut of_old = [
        vec![
            ("InstallTimeStamp", (BYTES, when.clone())),
            ("ComponentId", text(said("identifier")?)),
            ("Description", text(name)),
            ("LocDescription", text(name)),
        ],
        Vec::new(),
        vec![
            (
                "LowerRange",
                text(&joined(if is_filter && lower.is_empty() {
                    &["nolower"]
                } else {
                    &lower
                })),
            ),
            (
                "UpperRange",
                text(&joined(if upper.is_empty() {
                    &["noupper"]
                } else {
                    &upper
                })),
            ),
        ],
    ];
    if is_filter {
        of_old[1].push(("TimeStamp", (BYTES, when)));
        of_old[2].push(("FilterMediaTypes", text(&joined(&bottom))));
    }
    if let Some(name) = &bind_name {
        of_old[1].push(("BindForm", text(name)));
    }
    if let Some(about) = about {
        of_old[1].push(("HelpText", text(about)));
    }
    for one in below(node, "property") {
        let place = one.attribute("name").and_then(place);
        let Some((place, (kind, bytes))) = place.zip(value(one)) else {
            continue;
        };
        let (of, name) = match place {
            (0xF200, 0x02) => (0, "InfPath"),
            (0xF200, 0x04) => (0, "InfSection"),
            (0xF200, 0x06) => (0, "Characteristics"),
            (0xF1F0, 0x0A) => (1, "Service"),
            (0xF208, 0x3E) => (1, "ClsId"),
            _ => (0, ""),
        };
        if !name.is_empty() {
            let old = match kind {
                A_NUMBER => (NUMBER, bytes.clone()),
                A_GUID => text(one.attribute("value").unwrap_or_default()),
                _ => (TEXT, bytes.clone()),
            };
            of_old[of].push((name, old));
        }
        properties.push((place.0, place.1, (kind, bytes)));
    }
    let flat = |all: Vec<(&'static str, (u32, Vec<u8>))>| {
        let all = all.into_iter();
        all.map(|(name, (kind, bytes))| (name, kind, bytes))
            .collect()
    };
    let properties = properties.into_iter();
    Some(Component {
        list: list_of_it,
        class,
        guid,
        bind_name,
        properties: properties
            .map(|(list, number, (kind, bytes))| (list, number, kind, bytes))
            .collect(),
        kernel: flat(kernel),
        of_old: of_old.map(flat),
    })
}

fn joined(texts: &[&str]) -> String {
    texts.join(",")
}

/// What of the network the part has that `root` tells of.
pub fn components(root: Node) -> Vec<Component> {
    let all = below(root, "networkComponents").flat_map(|all| all.children());
    all.filter(Node::is_element).filter_map(component).collect()
}

impl Component {
    /// Puts it into the settings of the system.
    pub fn put(&self, system: &mut Settings) {
        const CONTROL: &str = r"ControlSet001\Control";
        let own = spelled(self.guid);
        let lists = format!(r"{CONTROL}\NetworkSetup2\{}", self.list);
        for (list, number, kind, bytes) in &self.properties {
            let path = format!(
                r"{lists}\{own}\Properties\{{a111{list:04x}-5923-47c0-9a68-d0bafb577901}}\{number:04x}"
            );
            system.key(&path).set("", PROPERTY | kind, bytes.clone());
        }
        if matches!(self.list, "Protocols" | "Filters") {
            let kernel = system.key(&format!(r"{lists}\{own}\Kernel"));
            for (name, kind, bytes) in &self.kernel {
                kernel.set(name, *kind, bytes.clone());
            }
        }
        if let Some(name) = &self.bind_name {
            let known = system.key(&format!(r"{lists}\Lookup"));
            known.set(name, BYTES, self.guid.to_vec());
        }
        let class = format!("{{{}-e325-11ce-bfc1-08002be10318}}", self.class);
        for (values, below) in self.of_old.iter().zip(["", r"\Ndi", r"\Ndi\Interfaces"]) {
            let key = system.key(&format!(r"{CONTROL}\Network\{class}\{own}{below}"));
            for (name, kind, bytes) in values {
                key.set(name, *kind, bytes.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    #[test]
    fn w_fr4_a_filter_and_a_protocol_are_where_the_makers_image_has_them() {
        let told = r#"<assembly><networkComponents>
            <filterDriver bindGuid="{b70d6460-3635-4d42-b866-b8ab1a24454c}" displayDescription="@a,-2" displayName="@a,-5"
                filterClass="ms_firewall_upper" hidden="true" identifier="ms_wfplwf_upper" mandatory="true" type="modifying"
                nonUserRemovable="true" unbindOnAttach="true" unbindOnDetach="false">
              <bind keyword="ethernet" ruleType="bottom"/><bind keyword="ms_wfp_security" ruleType="lower"/>
              <property name="NETSETUPPKEY_Driver_NtServiceName" type="string" value="WfpLwfs"/>
              <property name="NETSETUPPKEY_INF_Characteristics" type="uint32" value="0x40028"/>
            </filterDriver>
            <protocolDriver bindName="Tcpip" displayName="@t,-1" identifier="ms_tcpip">
              <bind keyword="ndis5" ruleType="lower"/><bind keyword="flpp4" ruleType="lower"/>
              <property name="NETSETUPPKEY_NetCfg_NotifyObjectClsid" type="guid"
                value="{A907657F-6FDF-11D0-8EFB-00C04FD912B2}"/>
              <property name="NETSETUPPKEY_Of_Later" type="string" value="x"/>
            </protocolDriver>
            <netAdapter id="{1}"/></networkComponents></assembly>"#;
        let document = Document::parse(told).unwrap();
        let all = components(document.root_element());
        assert_eq!(all.len(), 2);
        let mut system = Settings::default();
        all.iter().for_each(|one| one.put(&mut system));
        let value = |path: &str, name: &str| {
            let key = system.at(&format!(r"ControlSet001\Control\{path}"));
            key.and_then(|key| key.value(name)).cloned()
        };
        let filter = r"NetworkSetup2\Filters\{B70D6460-3635-4D42-B866-B8AB1A24454C}";
        let property = |list: &str, number: &str| {
            let path =
                format!(r"{filter}\Properties\{{a111{list}-5923-47c0-9a68-d0bafb577901}}\{number}");
            value(&path, "")
        };
        let own = guid("{b70d6460-3635-4d42-b866-b8ab1a24454c}").unwrap();
        assert_eq!(own[..8], [0x60, 0x64, 0x0D, 0xB7, 0x35, 0x36, 0x42, 0x4D]);
        assert_eq!(property("f1f7", "0002"), Some((0xFFFF_000D, own.to_vec())));
        assert_eq!(property("f1f7", "0014"), Some((0xFFFF_0011, vec![1])));
        assert_eq!(property("f1f7", "0016"), None);
        assert_eq!(
            property("f1f1", "0006"),
            Some((0xFFFF_2012, list(&["ethernet"])))
        );
        let kernel = format!(r"{filter}\Kernel");
        assert_eq!(
            value(&kernel, "FilterClass"),
            Some((TEXT, wide("ms_firewall_upper")))
        );
        assert_eq!(
            value(&kernel, "UnbindOnAttach"),
            Some((NUMBER, vec![1, 0, 0, 0]))
        );
        assert!(value(&kernel, "Optional").is_none());
        let (_, tcpip) = value(r"NetworkSetup2\Protocols\Lookup", "Tcpip").unwrap();
        assert_eq!(tcpip[..8], *b"PIPCT\0\0\0");
        let own = spelled(tcpip.try_into().unwrap());
        assert!(own.starts_with("{43504950-0054-0000-"));
        let old = format!(r"Network\{{4d36e975-e325-11ce-bfc1-08002be10318}}\{own}");
        assert_eq!(value(&old, "ComponentId"), Some((TEXT, wide("ms_tcpip"))));
        let range = value(&format!(r"{old}\Ndi\Interfaces"), "LowerRange");
        assert_eq!(range, Some((TEXT, wide("ndis5,flpp4"))));
        let class = value(&format!(r"{old}\Ndi"), "ClsId");
        assert_eq!(
            class,
            Some((TEXT, wide("{A907657F-6FDF-11D0-8EFB-00C04FD912B2}")))
        );
    }
}
