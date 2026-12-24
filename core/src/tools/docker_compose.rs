use std::sync::LazyLock;

use regex::Regex;

use crate::json::{Entry, Node, Scalar, scalar};
use crate::shell::{FlagSpec, parse_flags, split_with};
use crate::ui::Ui;
use crate::{Error, Result, js, yaml};

pub struct Compose {
    pub yaml: String,
    /// Flags that are not in the YAML, as they were written.
    pub unsupported: Vec<String>,
    /// Things that work differently, or that need a decision.
    pub notes: Vec<String>,
}

fn short(letter: char) -> Option<&'static str> {
    Some(match letter {
        'a' => "attach",
        'c' => "cpu-shares",
        'd' => "detach",
        'e' => "env",
        'h' => "hostname",
        'i' => "interactive",
        'l' => "label",
        'm' => "memory",
        'p' => "publish",
        'P' => "publish-all",
        'q' => "quiet",
        't' => "tty",
        'u' => "user",
        'v' => "volume",
        'w' => "workdir",
        _ => return None,
    })
}

/// Where the value of a flag goes.
#[derive(Clone, Copy)]
enum Target {
    /// Without a value. The field is "" when it needs more than setting it to true.
    Switch(&'static str),
    /// As it is, to a field with one value.
    Direct(&'static str),
    /// Same, for a field that holds a number.
    Number(&'static str),
    /// Can be repeated, for fields with a list.
    List(&'static str),
    /// For fields with names and values: --env A=1.
    Map(&'static str),
    Health(&'static str),
    /// With a value that is read on its own.
    Special,
    /// With a value, but without a place in a compose file.
    Dropped,
}

fn target(flag: &str) -> Option<Target> {
    use Target::{Direct, Dropped, Health, List, Map, Number, Special, Switch};
    Some(match flag {
        "detach" | "disable-content-trust" | "no-healthcheck" | "publish-all" | "quiet" | "rm" | "sig-proxy" | "use-api-socket" => Switch(""),
        "init" => Switch("init"),
        "interactive" => Switch("stdin_open"),
        "oom-kill-disable" => Switch("oom_kill_disable"),
        "privileged" => Switch("privileged"),
        "read-only" => Switch("read_only"),
        "tty" => Switch("tty"),
        "cgroup-parent" => Direct("cgroup_parent"),
        "cgroupns" => Direct("cgroup"),
        "cpu-period" => Number("cpu_period"),
        "cpu-quota" => Number("cpu_quota"),
        "cpu-rt-period" => Direct("cpu_rt_period"),
        "cpu-rt-runtime" => Direct("cpu_rt_runtime"),
        "cpu-shares" => Number("cpu_shares"),
        "cpus" => Number("cpus"),
        "cpuset-cpus" => Direct("cpuset"),
        "domainname" => Direct("domainname"),
        "hostname" => Direct("hostname"),
        "ipc" => Direct("ipc"),
        "isolation" => Direct("isolation"),
        "mac-address" => Direct("mac_address"),
        "memory" => Direct("mem_limit"),
        "memory-reservation" => Direct("mem_reservation"),
        "memory-swap" => Direct("memswap_limit"),
        "memory-swappiness" => Number("mem_swappiness"),
        "oom-score-adj" => Number("oom_score_adj"),
        "pid" => Direct("pid"),
        "pids-limit" => Number("pids_limit"),
        "platform" => Direct("platform"),
        "restart" => Direct("restart"),
        "runtime" => Direct("runtime"),
        "shm-size" => Direct("shm_size"),
        "stop-signal" => Direct("stop_signal"),
        "user" => Direct("user"),
        "userns" => Direct("userns_mode"),
        "uts" => Direct("uts"),
        "workdir" => Direct("working_dir"),
        "pull" => Direct("pull_policy"),
        "add-host" => List("extra_hosts"),
        "annotation" => List("annotations"),
        "cap-add" => List("cap_add"),
        "cap-drop" => List("cap_drop"),
        "device" => List("devices"),
        "device-cgroup-rule" => List("device_cgroup_rules"),
        "dns" => List("dns"),
        "dns-option" | "dns-opt" => List("dns_opt"),
        "dns-search" => List("dns_search"),
        "env-file" => List("env_file"),
        "expose" => List("expose"),
        "group-add" => List("group_add"),
        "label-file" => List("label_file"),
        "link" => List("external_links"),
        "publish" => List("ports"),
        "security-opt" => List("security_opt"),
        "tmpfs" => List("tmpfs"),
        "volumes-from" => List("volumes_from"),
        "env" => Map("environment"),
        "label" => Map("labels"),
        "sysctl" => Map("sysctls"),
        "storage-opt" => Map("storage_opt"),
        "health-interval" => Health("interval"),
        "health-retries" => Health("retries"),
        "health-start-period" => Health("start_period"),
        "health-start-interval" => Health("start_interval"),
        "health-timeout" => Health("timeout"),
        "name" | "network" | "net" | "network-alias" | "net-alias" | "ip" | "ip6" | "volume" | "mount" | "entrypoint" | "ulimit" | "log-driver"
        | "log-opt" | "gpus" | "health-cmd" | "stop-timeout" => Special,
        "attach" | "blkio-weight" | "blkio-weight-device" | "cidfile" | "cpu-count" | "cpu-percent" | "cpuset-mems" | "detach-keys"
        | "device-read-bps" | "device-read-iops" | "device-write-bps" | "device-write-iops" | "io-maxbandwidth" | "io-maxiops" | "kernel-memory"
        | "link-local-ip" | "volume-driver" => Dropped,
        _ => return None,
    })
}

/// Marks a "$" that the shell would expand, and that Compose can expand too.
const EXPANDED: char = '\u{e000}';
const FOLDER: &str = "\u{e000}{PWD}";

fn plain(value: &str) -> String {
    value.replace(EXPANDED, "$")
}

/// Any "$" that the shell would not expand is literal, and Compose needs it doubled.
fn text(value: &str) -> Node {
    Node::string(&plain(&value.replace('$', "$$")))
}

fn number(value: &str) -> Node {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?$").unwrap());
    if NUMBER.is_match(value) { Node::Literal(value.into()) } else { text(value) }
}

/// Fields in order. Setting one again keeps its place.
#[derive(Default)]
struct Fields(Vec<(String, Node)>);

impl Fields {
    fn set(&mut self, key: &str, value: Node) {
        match self.0.iter_mut().find(|(known, _)| known == key) {
            Some((_, old)) => *old = value,
            None => self.0.push((key.into(), value)),
        }
    }

    fn node(self) -> Node {
        Node::Object(self.0.into_iter().map(|(key, value)| Entry::new(key, value)).collect())
    }
}

fn object<const N: usize>(fields: [(&str, Node); N]) -> Node {
    Node::Object(fields.into_iter().map(|(key, value)| Entry::new(key, value)).collect())
}

#[derive(Default)]
struct Converter {
    service: Fields,
    lists: Vec<(&'static str, Vec<Node>)>,
    maps: Vec<(&'static str, Fields)>,
    networks: Vec<String>,
    aliases: Vec<String>,
    addresses: Vec<(&'static str, String)>,
    volumes: Vec<String>,
    name: Option<String>,
    unsupported: Vec<String>,
    notes: Vec<String>,
}

impl Converter {
    fn push(&mut self, field: &'static str, item: Node) {
        match self.lists.iter_mut().find(|(known, _)| *known == field) {
            Some((_, items)) => items.push(item),
            None => self.lists.push((field, vec![item])),
        }
    }

    fn put(&mut self, field: &'static str, key: &str, value: Node) {
        let at = self.maps.iter().position(|(known, _)| *known == field).unwrap_or_else(|| {
            self.maps.push((field, Fields::default()));
            self.maps.len() - 1
        });
        self.maps[at].1.set(key, value);
    }

    /// NAME=value. Without "=", `missing` is the value.
    fn put_pair(&mut self, field: &'static str, pair: &str, missing: Node) {
        match pair.split_once('=') {
            Some((key, value)) => self.put(field, &plain(key), text(value)),
            None => self.put(field, &plain(pair), missing),
        }
    }

    fn unsupported(&mut self, flag: impl Into<String>) {
        self.unsupported.push(flag.into());
    }

    fn note(&mut self, note: &str) {
        if !self.notes.iter().any(|known| known == note) {
            self.notes.push(note.into());
        }
    }

    fn switch(&mut self, flag: &str, field: &str) {
        match (flag, field) {
            ("no-healthcheck", _) => self.put("healthcheck", "disable", Node::bool(true)),
            ("detach", _) => self.note("-d no va en el archivo: usa «docker compose up -d»"),
            ("rm", _) => self.note("--rm no va en el archivo: «docker compose down» borra el contenedor, o usa «docker compose run --rm»"),
            (_, "") => self.unsupported(format!("--{flag}")),
            _ => self.service.set(field, Node::bool(true)),
        }
    }

    fn flag(&mut self, flag: &str, given: Option<&str>) {
        let value = given.unwrap_or_default();
        match target(flag) {
            Some(Target::Switch(field)) => {
                if given.is_none_or(|given| ["1", "t", "true"].iter().any(|yes| given.eq_ignore_ascii_case(yes))) {
                    self.switch(flag, field);
                }
            }
            Some(Target::Direct(field)) => self.service.set(field, text(value)),
            Some(Target::Number(field)) => self.service.set(field, number(value)),
            Some(Target::List(field)) => {
                self.push(field, text(value));
                if flag == "link" {
                    self.note("--link quedó como external_links; lo recomendable es poner los dos servicios en la misma red");
                }
            }
            // A variable without value is taken from the environment, also in Compose.
            Some(Target::Map(field)) => self.put_pair(field, value, if flag == "env" { Node::null() } else { Node::string("") }),
            Some(Target::Health(field)) => self.put("healthcheck", field, if field == "retries" { number(value) } else { text(value) }),
            Some(Target::Special) => self.special(flag, value),
            Some(Target::Dropped) | None => self.unsupported(format!("--{flag} {}", plain(value))),
        }
    }

    fn special(&mut self, flag: &str, value: &str) {
        match flag {
            "name" => {
                self.name = Some(value.into());
                self.service.set("container_name", text(value));
            }
            "network" | "net" => self.read_network(value),
            "network-alias" | "net-alias" => self.aliases.push(value.into()),
            "ip" => self.addresses.push(("ipv4_address", value.into())),
            "ip6" => self.addresses.push(("ipv6_address", value.into())),
            "volume" => {
                let volume = self.read_volume(value);
                self.push("volumes", text(&volume));
            }
            "mount" => {
                let mount = self.read_mount(value);
                self.push("volumes", mount);
            }
            "entrypoint" => self.service.set("entrypoint", Node::Array(if value.is_empty() { Vec::new() } else { vec![text(value)] })),
            "ulimit" => self.read_ulimit(value),
            "log-driver" => self.put("logging", "driver", text(value)),
            "log-opt" => self.put_pair("logging options", value, Node::string("")),
            "gpus" => self.read_gpus(value),
            "health-cmd" => self.put("healthcheck", "test", Node::Array(vec![Node::string("CMD-SHELL"), text(value)])),
            _ => {
                let is_number = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
                self.service.set("stop_grace_period", Node::string(&if is_number { format!("{value}s") } else { value.into() }));
            }
        }
    }

    fn read_network(&mut self, value: &str) {
        if matches!(value, "host" | "none" | "bridge" | "default") || value.strip_prefix("container:").is_some_and(|name| !name.is_empty()) {
            if value != "default" {
                self.service.set("network_mode", text(value));
            }
            return;
        }
        // --network name=red,alias=web,ip=…
        if !value.contains('=') {
            self.networks.push(plain(value));
            return;
        }
        for part in value.split(',') {
            let (key, setting) = part.split_once('=').unwrap_or((part, ""));
            match key {
                "name" => self.networks.push(plain(setting)),
                "alias" => self.aliases.push(setting.into()),
                "ip" => self.addresses.push(("ipv4_address", setting.into())),
                "ip6" => self.addresses.push(("ipv6_address", setting.into())),
                _ => self.unsupported(format!("--network {part}")),
            }
        }
    }

    fn add_volume(&mut self, name: &str) {
        if !self.volumes.iter().any(|known| known == name) {
            self.volumes.push(name.into());
        }
    }

    fn read_volume(&mut self, value: &str) -> String {
        // Only a plain name is a named volume; C:\… and paths are folders.
        if let Some((origin, _)) = value.split_once(':')
            && origin.len() > 1
            && origin.starts_with(|c: char| c.is_ascii_alphanumeric())
            && origin.chars().all(|c| js::is_word(c) || c == '.' || c == '-')
        {
            self.add_volume(origin);
        }
        // The current folder is the one with the compose file.
        let value = value.replacen(FOLDER, ".", 1);
        if value.starts_with(".:") { format!("./{}", &value[1..]) } else { value }
    }

    fn read_mount(&mut self, value: &str) -> Node {
        let mut fields = Fields(vec![("type".into(), Node::string("volume"))]);
        let mut origin = None;
        let mut is_volume = true;
        for part in value.split(',') {
            let (key, setting) = part.split_once('=').unwrap_or((part, ""));
            match key {
                "type" => {
                    is_volume &= setting.starts_with("volume");
                    fields.set("type", text(setting));
                }
                "source" | "src" => {
                    let source = text(&setting.replacen(FOLDER, ".", 1));
                    fields.set("source", source.clone());
                    origin = Some(source);
                }
                "target" | "destination" | "dst" => fields.set("target", text(setting)),
                "readonly" | "ro" => fields.set("read_only", Node::bool(matches!(setting, "" | "true" | "1"))),
                "bind-propagation" => fields.set("bind", object([("propagation", text(setting))])),
                "tmpfs-size" => fields.set("tmpfs", object([("size", number(setting))])),
                _ => self.unsupported(format!("--mount {}", plain(part))),
            }
        }
        if let Some(Node::Literal(raw)) = origin
            && is_volume
            && let Scalar::String(name) = scalar(&raw)
        {
            self.add_volume(&name);
        }
        fields.node()
    }

    fn read_ulimit(&mut self, value: &str) {
        static LIMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-z]+)=(-?[0-9]+)(?::(-?[0-9]+))?$").unwrap());
        let Some(found) = LIMIT.captures(value) else { return self.unsupported(format!("--ulimit {value}")) };
        let limit = match found.get(3) {
            None => number(&found[2]),
            Some(hard) => object([("soft", number(&found[2])), ("hard", number(hard.as_str()))]),
        };
        self.put("ulimits", &found[1], limit);
    }

    fn read_gpus(&mut self, value: &str) {
        static DEVICES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^"?device=([^"]+)"?$"#).unwrap());
        let is_count = value == "all" || (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()));
        let chosen = match DEVICES.captures(value) {
            Some(found) => ("device_ids", Node::Array(found[1].split(',').map(Node::string).collect())),
            None if is_count => ("count", number(value)),
            None => return self.unsupported(format!("--gpus {value}")),
        };
        let device = object([("driver", Node::string("nvidia")), chosen, ("capabilities", Node::Array(vec![Node::string("gpu")]))]);
        let reservations = object([("devices", Node::Array(vec![device]))]);
        self.service.set("deploy", object([("resources", object([("reservations", reservations)]))]));
    }

    fn finish(mut self, image: &str, args: &[String]) -> Compose {
        if let Some(at) = self.maps.iter().position(|(field, _)| *field == "logging options") {
            let (_, options) = self.maps.remove(at);
            self.put("logging", "options", options.node());
        }
        if !args.is_empty() {
            self.service.set("command", Node::Array(args.iter().map(|arg| text(arg)).collect()));
        }
        for (field, items) in std::mem::take(&mut self.lists) {
            self.service.set(field, Node::Array(items));
        }
        for (field, fields) in std::mem::take(&mut self.maps) {
            self.service.set(field, fields.node());
        }
        if !self.networks.is_empty() {
            let mut settings: Vec<Entry> = self.addresses.iter().map(|(key, value)| Entry::new(*key, text(value))).collect();
            if !self.aliases.is_empty() {
                settings.push(Entry::new("aliases", Node::Array(self.aliases.iter().map(|alias| text(alias)).collect())));
            }
            let networks = if settings.is_empty() {
                Node::Array(self.networks.iter().map(|network| Node::string(network)).collect())
            } else {
                let mut settings = Some(Node::Object(settings));
                let mut fields = Fields::default();
                for network in &self.networks {
                    fields.set(network, settings.take().unwrap_or_else(Node::null));
                }
                fields.node()
            };
            self.service.set("networks", networks);
            self.note("La red se marcó como external porque «docker run» usa una que ya existe. Quita esa línea para que la cree Compose");
        } else {
            self.unsupported.extend(self.aliases.iter().map(|alias| format!("--network-alias {alias}")));
            self.unsupported.extend(self.addresses.iter().map(|(_, address)| format!("--ip {address}")));
        }
        if !self.volumes.is_empty() {
            self.note("Los volúmenes con nombre conservan el que usa «docker run», para no perder los datos que ya tengan");
        }
        self.service.0.sort_by_key(|(field, _)| ORDER.iter().position(|known| known == field).unwrap_or(ORDER.len()));
        let name = service_name(self.name.as_deref().unwrap_or(image));
        let mut root = vec![Entry::new("services", Node::Object(vec![Entry::new(name, self.service.node())]))];
        if !self.networks.is_empty() {
            let mut fields = Fields::default();
            self.networks.iter().for_each(|network| fields.set(network, object([("external", Node::bool(true))])));
            root.push(Entry::new("networks", fields.node()));
        }
        if !self.volumes.is_empty() {
            let volume = |name: &String| Entry::new(name, object([("name", Node::string(name))]));
            root.push(Entry::new("volumes", Node::Object(self.volumes.iter().map(volume).collect())));
        }
        Compose { yaml: yaml::from_json(&Node::Object(root), 2), unsupported: self.unsupported, notes: self.notes }
    }
}

/// The usual order in compose files; the other fields go last.
const ORDER: [&str; 17] = [
    "image", "platform", "pull_policy", "container_name", "hostname", "restart", "entrypoint", "command", "working_dir", "user", "ports", "expose",
    "environment", "env_file", "volumes", "networks", "network_mode",
];

pub fn docker_run_to_compose(source: &str) -> Result<Compose> {
    static PROMPT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\$\s").unwrap());
    static PWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\$\(\s*pwd\s*\)|`\s*pwd\s*`|\$PWD|\$\{PWD\})$").unwrap());
    // Compose only understands plain variables.
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\$(?:([A-Za-z0-9_]+)|\{[A-Za-z0-9_]+(?::?[-?+][^}]*)?\})$").unwrap());
    // A pasted prompt goes away, but the positions of the errors stay.
    let without_prompt = PROMPT.find(source).map(|_| source.replacen('$', " ", 1));
    let command = split_with(without_prompt.as_deref().unwrap_or(source), |text| {
        if PWD.is_match(text) {
            return FOLDER.into();
        }
        match VARIABLE.captures(text) {
            Some(found) => match found.get(1) {
                Some(name) => format!("{EXPANDED}{{{}}}", name.as_str()),
                None => format!("{EXPANDED}{}", &text[1..]),
            },
            None => text.into(),
        }
    })?;
    let start = find_run(&command.words)?;
    let takes_value = |flag: &str| target(flag).map(|target| !matches!(target, Target::Switch(_)));
    let parsed = parse_flags(&command.words[start..], &FlagSpec { short: &short, takes_value: &takes_value, stop_at_argument: true, short_equals: true })?;
    let Some((image, args)) = parsed.rest.split_first() else {
        return Err(Error::new("Falta la imagen: docker run [opciones] imagen [comando]"));
    };
    let mut converter = Converter::default();
    for warning in command.warnings.iter().filter(|warning| !warning.starts_with("La variable") && !warning.starts_with("La sustitución")) {
        converter.note(warning);
    }
    // The value of an unknown flag looks like the image.
    if !parsed.unknown.is_empty() {
        let flags = parsed.unknown.join(" o ");
        converter.note(&format!("Se tomó «{image}» como imagen. Si es el valor de {flags}, escríbelo con «=» o quítalo"));
    }
    if command.words.iter().any(|word| word.contains(EXPANDED)) {
        converter.note("Las variables del shell quedaron como ${…}: Compose las toma del entorno o de un archivo .env");
    }
    converter.unsupported = parsed.unknown;
    converter.service.set("image", text(image));
    for flag in &parsed.flags {
        converter.flag(&flag.name, flag.value.as_deref());
    }
    Ok(converter.finish(image, args))
}

/// Index of the first word after "docker run".
fn find_run(words: &[String]) -> Result<usize> {
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or_default();
    let is_variable = |word: &str| {
        word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(js::is_word))
    };
    let mut i = 0;
    while word(i) == "sudo" || is_variable(word(i)) {
        i += 1;
    }
    if !matches!(word(i).rsplit('/').next(), Some("docker" | "podman" | "nerdctl")) {
        return Err(Error::new("El comando debe empezar por «docker run»"));
    }
    i += 1;
    if word(i) == "container" {
        i += 1;
    }
    if !matches!(word(i), "run" | "create") {
        let found = if word(i).is_empty() { String::new() } else { format!(", no «docker {}»", word(i)) };
        return Err(Error::new(format!("Solo se convierte «docker run» o «docker create»{found}")));
    }
    Ok(i + 1)
}

fn service_name(text: &str) -> String {
    let text = text.replace(EXPANDED, "");
    let base = text.rsplit('/').next().unwrap_or_default();
    let base = base[..base.find(['@', ':']).unwrap_or(base.len())].to_lowercase();
    let mut name = String::new();
    for c in base.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
            name.push(c);
        } else if !name.ends_with('\0') {
            name.push('\0');
        }
    }
    let name = name.replace('\0', "-");
    let name = name.trim_end_matches('-').trim_start_matches(['-', '_']);
    if name.is_empty() { "app".into() } else { name.into() }
}

pub fn show(ui: &mut Ui) {
    let source = ui.text("source");
    let result = (!js::is_blank(&source)).then(|| docker_run_to_compose(&source));
    let is_invalid = matches!(result, Some(Err(_)));
    let mut output = String::new();
    match result {
        Some(Err(error)) => {
            ui.error(&error, "source");
        }
        Some(Ok(compose)) => {
            ui.warnings_titled("Sin convertir (no se conocen o no existen en Compose)", compose.unsupported);
            ui.warnings_titled("Notas", compose.notes);
            output = compose.yaml;
        }
        None => {}
    }
    ui.split(|ui| {
        let placeholder = "docker run -d --name web \\\n  -p 8080:80 \\\n  -v ./html:/usr/share/nginx/html:ro \\\n  nginx:alpine";
        ui.panel("source", "docker run").lines(14).invalid(is_invalid).placeholder(placeholder);
        ui.output("compose.yaml", output).lines(14).save("compose.yaml");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{MINIFIED, stringify};
    use crate::ui::Driver;
    use crate::warnings::Warnings;

    fn run(command: &str) -> Compose {
        docker_run_to_compose(command).unwrap_or_else(|error| panic!("{command}: {error}"))
    }

    fn json(command: &str) -> String {
        stringify(&yaml::to_json(&run(command).yaml, &mut Warnings::default()).unwrap(), MINIFIED)
    }

    /// The only service of the result.
    fn service(command: &str) -> String {
        let Node::Object(root) = yaml::to_json(&run(command).yaml, &mut Warnings::default()).unwrap() else { panic!() };
        let Node::Object(services) = &root[0].value else { panic!() };
        stringify(&services[0].value, MINIFIED)
    }

    #[test]
    fn warns_that_the_value_of_an_unknown_flag_was_taken_for_the_image() {
        let result = run("docker run --raro x nginx");
        assert_eq!(result.unsupported, ["--raro"]);
        assert!(result.notes.len() == 1 && result.notes[0].contains("Se tomó «x» como imagen"));
    }

    #[test]
    fn converts_a_typical_command() {
        let result = run("docker run -d --name mi-db \\\n  -p 5432:5432 -e POSTGRES_PASSWORD='a b' -e TZ --restart=unless-stopped \\\n  -v pgdata:/var/lib/postgresql/data -v $(pwd)/init:/docker-entrypoint-initdb.d:ro postgres:16-alpine -c max_connections=200");
        let expected = "services:
  mi-db:
    image: postgres:16-alpine
    container_name: mi-db
    restart: unless-stopped
    command:
      - -c
      - max_connections=200
    ports:
      - 5432:5432
    environment:
      POSTGRES_PASSWORD: a b
      TZ: null
    volumes:
      - pgdata:/var/lib/postgresql/data
      - ./init:/docker-entrypoint-initdb.d:ro
volumes:
  pgdata:
    name: pgdata
";
        assert_eq!(result.yaml, expected);
        assert_eq!((result.unsupported.len(), result.notes.len()), (0, 3));
    }

    #[test]
    fn reads_joined_and_equals_forms() {
        assert_eq!(
            service("sudo docker container run -itp8080:80 -m=512m --cpus 1.5 --init=false -u1000:1000 nginx"),
            r#"{"image":"nginx","user":"1000:1000","ports":["8080:80"],"stdin_open":true,"tty":true,"mem_limit":"512m","cpus":1.5}"#
        );
    }

    #[test]
    fn names_the_service_after_the_image() {
        assert!(run("docker run ghcr.io/Org/My.App:1@sha256:abc").yaml.contains("\n  my-app:\n"));
        assert!(run("docker run localhost:5000/web").yaml.contains("\n  web:\n"));
    }

    #[test]
    fn converts_networks_health_checks_logs_limits_and_gpus() {
        let command = r#"docker run --network back --network-alias db --ip 10.0.0.2 --health-cmd "curl -f http://localhost || exit 1" --health-interval 30s --health-retries 3 --log-driver json-file --log-opt max-size=10m --ulimit nofile=1024:2048 --ulimit nproc=5 --gpus all --stop-timeout 5 --cap-add NET_ADMIN --sysctl net.core.somaxconn=1024 --label a.b=c --entrypoint sh x"#;
        assert_eq!(run(command).unsupported, [""; 0]);
        assert_eq!(
            json(command),
            r#"{"services":{"x":{"image":"x","entrypoint":["sh"],"networks":{"back":{"ipv4_address":"10.0.0.2","aliases":["db"]}},"deploy":{"resources":{"reservations":{"devices":[{"driver":"nvidia","count":"all","capabilities":["gpu"]}]}}},"stop_grace_period":"5s","cap_add":["NET_ADMIN"],"healthcheck":{"test":["CMD-SHELL","curl -f http://localhost || exit 1"],"interval":"30s","retries":3},"logging":{"driver":"json-file","options":{"max-size":"10m"}},"ulimits":{"nofile":{"soft":1024,"hard":2048},"nproc":5},"sysctls":{"net.core.somaxconn":"1024"},"labels":{"a.b":"c"}}},"networks":{"back":{"external":true}}}"#
        );
        assert_eq!(service("docker run --net=host x"), r#"{"image":"x","network_mode":"host"}"#);
    }

    #[test]
    fn converts_mounts() {
        assert_eq!(
            json(r#"docker run --mount type=bind,source="$(pwd)"/a,target=/a,readonly --mount source=vol,target=/v --mount type=tmpfs,dst=/t x"#),
            r#"{"services":{"x":{"image":"x","volumes":[{"type":"bind","source":"./a","target":"/a","read_only":true},{"type":"volume","source":"vol","target":"/v"},{"type":"tmpfs","target":"/t"}]}},"volumes":{"vol":{"name":"vol"}}}"#
        );
    }

    #[test]
    fn keeps_literal_dollars_and_shell_variables_apart() {
        let command = r#"docker run -e A='$x' -e B=$HOME -e "C=${D}-\$5" x"#;
        assert_eq!(service(command), r#"{"image":"x","environment":{"A":"$$x","B":"${HOME}","C":"${D}-$$5"}}"#);
        assert!(run(command).notes.concat().contains("${…}"));
    }

    #[test]
    fn does_not_take_folders_or_windows_paths_for_volumes() {
        for volume in ["./a:/a", "/a:/a", "~/a:/a", "C:\\\\a:/a", "/only"] {
            assert!(!run(&format!("docker run -v {volume} x")).yaml.contains("\nvolumes:"), "{volume}");
        }
    }

    #[test]
    fn lists_what_it_leaves_out() {
        assert_eq!(run("docker run --nueva -P --cidfile /tmp/x --blkio-weight=5 x").unsupported, ["--nueva", "--publish-all", "--cidfile /tmp/x", "--blkio-weight 5"]);
        assert_eq!(run("docker run --network-alias a x").unsupported, ["--network-alias a"]);
        assert_eq!(run("docker run --rm x | cat").notes.len(), 2);
    }

    #[test]
    fn rejects_what_it_cannot_convert() {
        for (command, message) in [
            ("ls", "docker run"),
            ("docker ps", "no «docker ps»"),
            ("docker run -d", "Falta la imagen"),
            ("docker run -p", "le falta su valor"),
            ("docker run 'x", "sin cerrar"),
        ] {
            assert!(docker_run_to_compose(command).err().unwrap().message.contains(message), "{command}");
        }
        assert_eq!(docker_run_to_compose("$ docker run 'x").err().unwrap().offset, Some(13));
    }

    #[test]
    fn shows_the_result_and_the_notes() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "docker run --rm -P nginx");
        assert!(tool.output("compose.yaml").starts_with("services:\n  nginx:"));
        assert!(tool.view.find("warnings:Notas").is_some());
    }
}
