//! What a part lets in from the network and out to it: the rules of the firewall, and the addresses of the web at which a
//! program that is no administrator's may listen. A rule is a text whose form its maker has published (MS-GPFAS), and what
//! some of its words need of a newer form is in their names.

use dsw_nt::settings::{wide, BYTES, TEXT};
use roxmltree::Node;

use super::chosen::below;
use super::says::{File, Says};
use crate::rights::of_text;

const RULES: &str = r"ControlSet001\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";
const ADDRESSES: &str = r"ControlSet001\Services\HTTP\Parameters\UrlAclInfo";

/// The name of a port, or of an address, by how new a form it needs. `None` for a word that nobody published.
fn door(name: &str, door: &str) -> Option<String> {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|it| it.is_ascii_digit());
    let is_range = door
        .split_once('-')
        .is_some_and(|(first, last)| is_number(first) && is_number(last));
    let is_port = name.ends_with("Port");
    let what = match &*door.to_ascii_lowercase() {
        "ply2renders" if !is_port => "2",
        _ if !is_port => "",
        "iphttpsin" | "iphttpsout" => "2_10",
        "ply2disc" => "2_20",
        "rpc" | "rpc-epmap" | "teredo" => "",
        _ if is_range => "2_10",
        _ if is_number(door) => "",
        _ => return None,
    };
    // Whoever lets the one through lets its other half through as well.
    let other = match &*door.to_ascii_lowercase() {
        "iphttpsin" => format!("{name}{what}=IPTLSIn|"),
        "iphttpsout" => format!("{name}{what}=IPTLSOut|"),
        _ => String::new(),
    };
    Some(format!("{other}{name}{what}={door}|"))
}

/// The rule that `node` says, with its name.
fn rule(node: Node) -> Option<(String, String)> {
    // The parts do not agree on which letters are large.
    let said = |name: &str| {
        let mut all = node.attributes();
        let found = all.find(|it| it.name().eq_ignore_ascii_case(name));
        found.map(|it| it.value().trim())
    };
    let one_of = |name: &str, all: [&'static str; 2]| {
        let word = said(name)?;
        all.into_iter().find(|one| one.eq_ignore_ascii_case(word))
    };
    let mut rule = format!(
        "v2.33|Action={}|Active={}|Dir={}|",
        one_of("action", ["Allow", "Block"])?,
        one_of("active", ["TRUE", "FALSE"])?,
        one_of("dir", ["In", "Out"])?
    );
    if let Some(protocol) = said("protocol") {
        let number = match &*protocol.to_ascii_lowercase() {
            "tcp" => "6",
            "udp" => "17",
            number if number.parse::<u8>().is_ok() => protocol,
            _ => return None,
        };
        rule += &format!("Protocol={number}|");
    }
    if let Some(all) = said("profile") {
        const ALL: [&str; 3] = ["Domain", "Private", "Public"];
        let find = |word: &str| ALL.iter().find(|one| one.eq_ignore_ascii_case(word.trim()));
        let found: Vec<_> = all.split(',').map(find).collect::<Option<_>>()?;
        // One that is for each of them does not say so.
        if found.len() < ALL.len() {
            found
                .iter()
                .for_each(|one| rule += &format!("Profile={one}|"));
        }
    }
    for name in ["ICMP4", "ICMP6"] {
        for one in said(name).iter().flat_map(|all| all.split(',')) {
            rule += &format!("{name}={}|", one.trim());
        }
    }
    for name in ["LPort", "RPort", "LA4", "LA6", "RA4", "RA6"] {
        for one in said(name).iter().flat_map(|all| all.split(',')) {
            rule += &door(name, one.trim())?;
        }
    }
    for (name, from) in [
        ("App", "binary"),
        ("Svc", "svc"),
        ("Name", "name"),
        ("Desc", "desc"),
        ("LUAuth", "luauth"),
        ("EmbedCtxt", "group"),
    ] {
        if let Some(said) = said(from) {
            rule += &format!("{name}={said}|");
        }
    }
    if let Some(edge) = one_of("edge", ["TRUE", "FALSE"]) {
        rule += &format!("Edge={edge}|");
    }
    if let Some(who) = said("edgedefer").filter(|who| !who.eq_ignore_ascii_case("none")) {
        rule += &format!("Defer={who}|");
    }
    if let Some(key) = said("ttk") {
        let form = match key {
            "ProxSharing" => "",
            "WFDPrint" | "WFDDisplay" => "2_22",
            "UPnP" | "WFDKmDriver" => "2_27",
            "WFDCDPSvc" => "2_28",
            _ => return None,
        };
        rule += &format!("TTK{form}={key}|");
    }
    Some((said("internalName")?.to_owned(), rule))
}

/// What the part that `root` tells of lets through, and how much of it is not understood. A rule of which a word is not
/// known is left out whole: it would let through what nobody said.
pub fn doors(root: Node) -> (Vec<Says>, usize) {
    let mut left = 0;
    let mut values = Vec::new();
    for one in below(root, "firewallRule") {
        match rule(one) {
            Some((name, rule)) => values.push((name, (TEXT, wide(&rule)))),
            None => left += 1,
        }
    }
    let mut all = Vec::new();
    if !values.is_empty() {
        all.push(Says::of(File::System, RULES.to_owned(), values));
    }
    let mut values = Vec::new();
    for one in below(root, "HTTPAI").flat_map(|all| below(all, "AddUrl")) {
        let who = one.attribute("sddl").and_then(|who| of_text(who).ok());
        match one.attribute("url").zip(who) {
            Some((address, who)) => values.push((address.to_owned(), (BYTES, who))),
            None => left += 1,
        }
    }
    if !values.is_empty() {
        all.push(Says::of(File::System, ADDRESSES.to_owned(), values));
    }
    (all, left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsw_nt::settings::Settings;
    use roxmltree::Document;

    #[test]
    fn w_fr1_a_rule_of_the_firewall_is_written_as_the_makers_image_has_it() {
        let told = r#"<assembly>
            <firewallRule InternalName="a" Action="allow" Active="true" Dir="out" Protocol="TCP" profile="Private, Public"
                RPort="IPHTTPSOut,80" RA4="LocalSubnet" binary="%SystemRoot%\s.exe" Svc="s" Name="n" Desc="d" group="g"
                Edge="true" edgedefer="None"/>
            <firewallRule internalName="b" action="Allow" active="FALSE" dir="In" protocol="17"
                profile="Domain,Private,Public" lport="8554-8558" RA6="Ply2Renders" name="n" ttk="UPnP"/>
            <firewallRule internalName="c" action="Allow" active="TRUE" dir="In" lport="SomethingNew"/>
        </assembly>"#;
        let document = Document::parse(told).unwrap();
        let (all, left) = doors(document.root_element());
        assert_eq!(left, 1);
        let mut settings = Settings::default();
        all.into_iter().for_each(|one| one.put(&mut settings));
        let rules = settings.at(RULES).unwrap();
        let one = "v2.33|Action=Allow|Active=TRUE|Dir=Out|Protocol=6|Profile=Private|Profile=Public|\
                   RPort2_10=IPTLSOut|RPort2_10=IPHTTPSOut|RPort=80|RA4=LocalSubnet|App=%SystemRoot%\\s.exe|Svc=s|\
                   Name=n|Desc=d|EmbedCtxt=g|Edge=TRUE|";
        assert_eq!(rules.value("a"), Some(&(TEXT, wide(one))));
        let two = "v2.33|Action=Allow|Active=FALSE|Dir=In|Protocol=17|LPort2_10=8554-8558|RA62=Ply2Renders|Name=n|\
                   TTK2_27=UPnP|";
        assert_eq!(rules.value("b"), Some(&(TEXT, wide(two))));
        assert_eq!(rules.value("c"), None);
    }
}
