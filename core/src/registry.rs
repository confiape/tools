//! Every tool, in the order of the menu.

use crate::tools;
use crate::ui::Ui;

pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
}

/// From the most general to the most specific.
pub const CATEGORIES: &[Category] = &[
    Category { id: "data", name: "Datos" },
    Category { id: "text", name: "Texto" },
    Category { id: "encoding", name: "Codificación" },
    Category { id: "documents", name: "Documentos" },
    Category { id: "files", name: "Archivos" },
    Category { id: "media", name: "Imágenes y video" },
    Category { id: "web", name: "Web" },
    Category { id: "network", name: "Red" },
    Category { id: "devops", name: "DevOps" },
    Category { id: "units", name: "Conversores y tiempo" },
];

#[derive(Clone, Copy)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Id of its category.
    pub category: &'static str,
    /// Extra terms for the search.
    pub keywords: &'static [&'static str],
    /// Describes the screen. Runs again after every event.
    pub show: fn(&mut Ui),
}

pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|tool| tool.id == id)
}

pub const TOOLS: &[Tool] = &[
    Tool {
        id: "json-pretty",
        name: "JSON Pretty",
        description: "Formatear, minificar y validar JSON",
        category: "data",
        keywords: &["formatear", "minificar", "validar", "indentar", "format", "minify", "validate", "beautify"],
        show: tools::json_pretty::show,
    },
    Tool {
        id: "data-convert",
        name: "JSON, YAML, TOML y XML",
        description: "Convertir entre los cuatro formatos",
        category: "data",
        keywords: &["convertir", "conversor", "converter", "yml", "json a yaml", "yaml a json", "json a toml", "json a xml", "xml a json"],
        show: tools::data_convert::show,
    },
    Tool {
        id: "csv-json",
        name: "CSV y JSON",
        description: "Tabla a JSON y al revés",
        category: "data",
        keywords: &["convertir", "tsv", "excel", "tabla", "separador", "csv a json", "json a csv"],
        show: tools::csv_json::show,
    },
    Tool {
        id: "jsonpath",
        name: "JSONPath",
        description: "Consultar partes de un JSON",
        category: "data",
        keywords: &["consulta", "query", "filtro", "jq", "rfc 9535", "buscar en json"],
        show: tools::jsonpath::show,
    },
    Tool {
        id: "yaml-validate",
        name: "Validar YAML",
        description: "Errores, claves repetidas y varios documentos",
        category: "data",
        keywords: &["yaml", "yml", "validador", "lint", "linter", "sintaxis", "validate"],
        show: tools::yaml_validate::show,
    },
    Tool {
        id: "markup-format",
        name: "Formatear XML y HTML",
        description: "Indentar, minificar y validar",
        category: "data",
        keywords: &["xml", "html", "svg", "formatter", "pretty", "indentar", "minificar", "beautify"],
        show: tools::markup_format::show,
    },
    Tool {
        id: "text-diff",
        name: "Comparar textos",
        description: "Diferencias por línea y por palabra",
        category: "text",
        keywords: &["diff", "comparar", "diferencias", "patch", "parche", "compare"],
        show: tools::text_diff::show,
    },
    Tool {
        id: "text-case",
        name: "Mayúsculas y estilos",
        description: "camelCase, snake_case, Título y otros",
        category: "text",
        keywords: &["case", "converter", "camelcase", "pascalcase", "snake_case", "kebab-case", "constant_case", "titulo", "minusculas", "uppercase", "lowercase", "title"],
        show: tools::text_case::show,
    },
    Tool {
        id: "lines",
        name: "Ordenar líneas",
        description: "Ordenar, quitar repetidas y vacías",
        category: "text",
        keywords: &["lineas", "sort", "dedupe", "deduplicar", "duplicados", "repetidas", "unique", "uniq", "trim", "ordenar"],
        show: tools::lines::show,
    },
    Tool {
        id: "slug",
        name: "Slug",
        description: "Texto para URLs y nombres de archivo",
        category: "text",
        keywords: &["slugify", "url", "permalink", "acentos", "nombre de archivo"],
        show: tools::slug::show,
    },
    Tool {
        id: "markdown",
        name: "Ver Markdown",
        description: "Vista previa de un .md, sin conexión",
        category: "text",
        keywords: &["markdown", "md", "preview", "vista previa", "readme", "github"],
        show: tools::markdown::show,
    },
    Tool {
        id: "markdown-table",
        name: "Tabla de Markdown",
        description: "Editar o importar una tabla",
        category: "text",
        keywords: &["markdown", "md", "table", "tabla", "generador", "columnas"],
        show: tools::markdown_table::show,
    },
    Tool {
        id: "base64",
        name: "Base64",
        description: "Texto, archivos e imágenes",
        category: "encoding",
        keywords: &["b64", "codificar", "decodificar", "imagen", "archivo", "data uri", "encode", "decode", "image"],
        show: tools::base64::show,
    },
    Tool {
        id: "url",
        name: "URL",
        description: "Codificar, decodificar y analizar URLs",
        category: "encoding",
        keywords: &["uri", "percent", "query", "parametros", "parser", "codificar", "decodificar", "encode", "decode", "enlace"],
        show: tools::url::show,
    },
    Tool {
        id: "escape",
        name: "Escapar JSON, SQL y shell",
        description: "Cadenas listas para pegar",
        category: "encoding",
        keywords: &["escape", "unescape", "escapar", "comillas", "quote", "string", "bash", "sh", "sql", "json", "literal"],
        show: tools::escape::show,
    },
    Tool {
        id: "hex-text",
        name: "Texto, hex y binario",
        description: "Bytes UTF-8 en tres vistas",
        category: "encoding",
        keywords: &["hexadecimal", "binary", "bytes", "utf-8", "ascii", "string"],
        show: tools::hex_text::show,
    },
    Tool {
        id: "unicode-escape",
        name: "Escapes Unicode",
        description: "Secuencias \\uXXXX, \\u{…}, \\n y \\t",
        category: "encoding",
        keywords: &["unicode", "escape", "unescape", "codigo", "emoji", "string", "javascript", "json"],
        show: tools::unicode_escape::show,
    },
    Tool {
        id: "html-entities",
        name: "Entidades HTML",
        description: "Codificar y decodificar &entidades;",
        category: "encoding",
        keywords: &["html", "entities", "escape", "xml", "amp", "codificar", "decodificar"],
        show: tools::html_entities::show,
    },
    Tool {
        id: "base32-58",
        name: "Base32 y Base58",
        description: "RFC 4648 y alfabeto de Bitcoin",
        category: "encoding",
        keywords: &["base32", "base58", "b32", "b58", "bitcoin", "totp", "codificar", "decodificar"],
        show: tools::base32_58::show,
    },
    Tool {
        id: "pdf-view",
        name: "Ver PDF",
        description: "Página por página, sin cambiar el archivo",
        category: "documents",
        keywords: &["abrir pdf", "leer pdf", "visor", "visualizar", "lector", "viewer", "reader"],
        show: tools::pdf_view::show,
    },
    Tool {
        id: "pdf-merge",
        name: "Unir PDF",
        description: "Varios PDF en uno, en el orden que quieras",
        category: "documents",
        keywords: &["juntar", "juntar pdf", "combinar", "merge", "join"],
        show: tools::pdf_files::merge,
    },
    Tool {
        id: "pdf-pages",
        name: "Páginas de PDF",
        description: "Extraer, dividir, eliminar y girar páginas",
        category: "documents",
        keywords: &["split", "separar", "partir", "dividir pdf", "cortar pdf", "rotar", "rotate", "extract", "borrar páginas"],
        show: tools::pdf_files::pages,
    },
    Tool {
        id: "pdf-compress",
        name: "Comprimir PDF",
        description: "Reducir el tamaño de sus fotos",
        category: "documents",
        keywords: &["reducir pdf", "optimizar", "compress", "achicar", "peso"],
        show: tools::pdf_files::compress,
    },
    Tool {
        id: "images-pdf",
        name: "Imágenes a PDF",
        description: "Una página por imagen",
        category: "documents",
        keywords: &["jpg a pdf", "png a pdf", "foto a pdf", "escanear", "image to pdf"],
        show: tools::pdf_files::from_images,
    },
    Tool {
        id: "pdf-images",
        name: "PDF a imágenes",
        description: "Cada página en JPEG o PNG",
        category: "documents",
        keywords: &["pdf a jpg", "pdf a png", "convertir pdf", "render"],
        show: tools::pdf_files::to_images,
    },
    Tool {
        id: "sheet-view",
        name: "Ver Excel",
        description: "Las hojas de un .xlsx, y guardarlas en CSV",
        category: "documents",
        keywords: &["abrir excel", "leer excel", "xlsx", "xlsm", "hoja de cálculo", "planilla", "spreadsheet", "excel a csv", "xlsx a csv"],
        show: tools::sheet_view::show,
    },
    // It needs a program of others, and Android only runs what comes in the application.
    #[cfg(not(target_os = "android"))]
    Tool {
        id: "word-view",
        name: "Ver Word",
        description: "Un .docx página por página",
        category: "documents",
        keywords: &["abrir word", "leer word", "docx", "documento", "doc", "visor"],
        show: tools::office::view,
    },
    #[cfg(not(target_os = "android"))]
    Tool {
        id: "office-pdf",
        name: "Word y Excel a PDF",
        description: "Convertir uno o varios .docx y .xlsx",
        category: "documents",
        keywords: &["docx a pdf", "xlsx a pdf", "word a pdf", "excel a pdf", "convertir a pdf", "office"],
        show: tools::office::to_pdf,
    },
    Tool {
        id: "archive",
        name: "Comprimir y descomprimir",
        description: "Abrir y crear ZIP, TAR.GZ y 7z",
        category: "files",
        keywords: &["zip", "unzip", "tar", "gz", "tgz", "7z", "7zip", "extraer", "xz", "rar"],
        show: tools::archive::show,
    },
    // Other applications lend their files to an Android one, but not to change their names.
    #[cfg(not(target_os = "android"))]
    Tool {
        id: "rename",
        name: "Renombrar archivos",
        description: "Muchos a la vez, con vista previa",
        category: "files",
        keywords: &["rename", "nombres", "numerar", "prefijo", "sufijo", "extensión", "lote", "batch"],
        show: tools::rename_files::show,
    },
    // An Android application only sees the files that it is given.
    #[cfg(not(target_os = "android"))]
    Tool {
        id: "disk-usage",
        name: "Espacio en disco",
        description: "Qué ocupa más en una carpeta, y a la papelera",
        category: "files",
        keywords: &["limpiar", "limpieza", "liberar espacio", "tamaño de carpetas", "peso", "archivos grandes", "disk usage", "du", "papelera", "disco lleno"],
        show: tools::disk_usage::show,
    },
    Tool {
        id: "image-convert",
        name: "Convertir imágenes",
        description: "Comprimir, cambiar tamaño y formato",
        category: "media",
        keywords: &["comprimir imagen", "redimensionar", "resize", "jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "svg a png", "reducir foto"],
        show: tools::images::convert,
    },
    Tool {
        id: "image-metadata",
        name: "Metadatos de imágenes",
        description: "Ver y quitar EXIF, GPS y otros datos",
        category: "media",
        keywords: &["exif", "gps", "ubicación", "cámara", "privacidad", "metadata", "xmp"],
        show: tools::images::metadata,
    },
    Tool {
        id: "image-text",
        name: "Texto de una imagen",
        description: "OCR sin conexión para fotos y capturas",
        category: "media",
        keywords: &["ocr", "reconocer texto", "leer", "extraer texto", "captura", "escanear", "transcribir", "image to text", "screenshot"],
        show: tools::image_text::show,
    },
    Tool {
        id: "video-gif",
        name: "Video a GIF",
        description: "Parte de un video como animación",
        category: "media",
        keywords: &["gif", "animación", "convertir video", "mp4 a gif", "clip", "video to gif"],
        show: tools::media_files::gif,
    },
    Tool {
        id: "video-cut",
        name: "Recortar video y audio",
        description: "Guardar una parte sin perder calidad",
        category: "media",
        keywords: &["cortar", "trim", "cut", "clip", "mp4", "mp3", "webm", "mkv", "dividir video"],
        show: tools::media_files::cut,
    },
    Tool {
        id: "audio-extract",
        name: "Extraer audio",
        description: "De un video o un audio a MP3 o M4A",
        category: "media",
        keywords: &["mp3", "m4a", "sonido", "convertir audio", "video a mp3", "musica", "wav a mp3", "opus a mp3", "extract audio"],
        show: tools::media_files::audio,
    },
    #[cfg(any(target_os = "linux", windows))]
    Tool {
        id: "listener",
        name: "Traducir lo que suena",
        description: "El sonido del equipo, de inglés a español",
        category: "media",
        keywords: &["traductor", "traducir", "subtitulos", "ingles", "español", "transcribir", "audio", "reunion", "translate", "subtitles", "whisper"],
        show: tools::listener::show,
    },
    Tool {
        id: "video-download",
        name: "Descargar video",
        description: "Video, audio o listas de YouTube y otros sitios",
        category: "media",
        keywords: &["youtube", "yt", "mp4", "m4a", "mp3", "audio", "musica", "descargar", "bajar", "download", "lista", "playlist", "tiktok", "instagram", "facebook", "twitter", "x", "twitch"],
        show: tools::video_download::show,
    },
    Tool {
        id: "curl-code",
        name: "cURL a código",
        description: "JS fetch, Python requests y Rust reqwest",
        category: "web",
        keywords: &["curl", "fetch", "python", "requests", "rust", "reqwest", "http", "api", "javascript"],
        show: tools::curl_code::show,
    },
    Tool {
        id: "http-status",
        name: "Códigos HTTP",
        description: "Qué significa cada código",
        category: "web",
        keywords: &["http", "status", "404", "500", "502", "error", "rest", "api", "codigo de estado"],
        show: tools::http_status::show,
    },
    Tool {
        id: "user-agent",
        name: "User-Agent",
        description: "Navegador, sistema y dispositivo probables",
        category: "web",
        keywords: &["ua", "useragent", "navegador", "browser", "parser", "bot"],
        show: tools::user_agent::show,
    },
    Tool {
        id: "send-files",
        name: "Enviar entre dispositivos",
        description: "Archivos y texto entre el PC y el móvil, en la misma Wi-Fi",
        category: "network",
        keywords: &["enviar", "recibir", "compartir", "transferir", "send", "share", "airdrop", "localsend", "wifi", "archivos", "movil", "celular"],
        show: tools::send_files::show,
    },
    Tool {
        id: "my-ip",
        name: "Mi IP",
        description: "Direcciones de este equipo y su IP pública",
        category: "network",
        keywords: &["ip", "publica", "public", "direccion", "address", "ipv4", "ipv6", "interfaz"],
        show: tools::my_ip::show,
    },
    Tool {
        id: "network-scan",
        name: "Dispositivos de la red",
        description: "Quién está conectado a tu red local",
        category: "network",
        keywords: &["escanear", "scan", "lan", "wifi", "mdns", "dispositivos", "arp", "mac", "nmap", "bonjour"],
        show: tools::network_scan::show,
    },
    Tool {
        id: "http-client",
        name: "Cliente HTTP",
        description: "Hacer peticiones a una API y ver la respuesta",
        category: "network",
        keywords: &["http", "https", "api", "rest", "postman", "curl", "get", "post", "json", "request", "peticion"],
        show: tools::http_client::show,
    },
    Tool {
        id: "dns",
        name: "Consulta DNS",
        description: "Registros A, AAAA, CNAME, MX, TXT, NS, SOA y PTR",
        category: "network",
        keywords: &["dns", "dig", "nslookup", "dominio", "mx", "txt", "cname", "ptr", "resolver"],
        show: tools::dns_lookup::show,
    },
    Tool {
        id: "ping",
        name: "Ping y traceroute",
        description: "Si un equipo responde y por dónde se llega",
        category: "network",
        keywords: &["ping", "traceroute", "tracert", "icmp", "latencia", "latency", "ruta", "saltos"],
        show: tools::ping::show,
    },
    Tool {
        id: "port-check",
        name: "Probar puerto",
        description: "Si un puerto TCP está abierto",
        category: "network",
        keywords: &["puerto", "port", "tcp", "telnet", "nc", "netcat", "abierto", "firewall"],
        show: tools::port_check::show,
    },
    Tool {
        id: "wake-on-lan",
        name: "Encender un equipo",
        description: "Wake-on-LAN: despertar un PC de la red",
        category: "network",
        keywords: &["wol", "wake", "lan", "magic", "packet", "encender", "mac", "despertar"],
        show: tools::wake_on_lan::show,
    },
    Tool {
        id: "cidr",
        name: "Calculadora IP y CIDR",
        description: "Redes, máscaras y subredes IPv4 e IPv6",
        category: "network",
        keywords: &["ip", "cidr", "subred", "subnet", "mascara", "netmask", "ipv4", "ipv6", "red", "network", "broadcast"],
        show: tools::cidr::show,
    },
    Tool {
        id: "docker-compose",
        name: "docker run a compose",
        description: "Pasar un comando a compose.yaml",
        category: "devops",
        keywords: &["docker", "compose", "docker-compose", "composerize", "contenedor", "container", "podman", "yaml"],
        show: tools::docker_compose::show,
    },
    Tool {
        id: "env-convert",
        name: ".env y ConfigMap",
        description: "Convertir entre .env, JSON, YAML y ConfigMap",
        category: "devops",
        keywords: &["dotenv", "env", "variables de entorno", "environment", "configmap", "kubernetes", "k8s", "json", "yaml"],
        show: tools::env_convert::show,
    },
    Tool {
        id: "k8s-secret",
        name: "Secret de Kubernetes",
        description: "Ver en claro los data de un Secret",
        category: "devops",
        keywords: &["k8s", "kubernetes", "secret", "yaml", "base64", "stringdata", "decodificar", "kubectl"],
        show: tools::k8s_secret::show,
    },
    Tool {
        id: "chmod",
        name: "chmod",
        description: "Permisos rwx, octal y simbólico",
        category: "devops",
        keywords: &["permisos", "permissions", "unix", "linux", "octal", "rwx", "setuid", "sticky"],
        show: tools::chmod::show,
    },
    Tool {
        id: "calculator",
        name: "Calculadora",
        description: "Escribe la cuenta y ve el resultado",
        category: "units",
        keywords: &["calcular", "cuenta", "operaciones", "sumar", "restar", "multiplicar", "dividir", "porcentaje", "raiz", "potencia", "calculator", "math"],
        show: tools::calculator::show,
    },
    Tool {
        id: "number-base",
        name: "Bases numéricas",
        description: "Decimal, hexadecimal, binario y octal",
        category: "units",
        keywords: &["decimal", "hexadecimal", "binario", "octal", "binary", "hex", "radix", "numero", "bigint"],
        show: tools::number_base::show,
    },
    Tool {
        id: "bytes",
        name: "Tamaños en bytes",
        description: "KB, MB y GB frente a KiB, MiB y GiB",
        category: "units",
        keywords: &["kb", "mb", "gb", "tb", "kib", "mib", "gib", "tib", "almacenamiento", "size", "convertir"],
        show: tools::bytes::show,
    },
    Tool {
        id: "world-clock",
        name: "Reloj mundial",
        description: "La hora actual en varias zonas",
        category: "units",
        keywords: &["hora", "zona horaria", "timezone", "utc", "clock", "time", "ciudad", "gmt"],
        show: tools::world_clock::show,
    },
    Tool {
        id: "calendar",
        name: "Calendario",
        description: "Los meses, con los feriados del Perú",
        category: "units",
        keywords: &["feriados", "peru", "mes", "fecha", "semana santa", "festivos", "calendar", "holidays"],
        show: tools::calendar::show,
    },
    Tool {
        id: "timer",
        name: "Cronómetro y temporizador",
        description: "Con vueltas y alarma",
        category: "units",
        keywords: &["cronometro", "temporizador", "timer", "stopwatch", "alarma", "cuenta atras", "countdown", "pomodoro", "vueltas"],
        show: tools::timer::show,
    },
]; 

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_categories_exist() {
        for (i, tool) in TOOLS.iter().enumerate() {
            assert!(tool.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{}", tool.id);
            assert!(TOOLS[..i].iter().all(|other| other.id != tool.id), "{}", tool.id);
            assert!(CATEGORIES.iter().any(|category| category.id == tool.category), "{}", tool.id);
        }
    }

    /// An open category has to fit in the menu without scrolling.
    #[test]
    fn categories_have_a_few_tools_that_go_together() {
        let mut order: Vec<&str> = TOOLS.iter().map(|tool| tool.category).collect();
        order.dedup();
        assert_eq!(order, CATEGORIES.iter().map(|category| category.id).collect::<Vec<_>>());
        assert!(CATEGORIES.iter().all(|category| TOOLS.iter().filter(|tool| tool.category == category.id).count() < 10));
    }

    #[test]
    fn finds_each_tool_by_its_usual_names() {
        for (query, id) in [
            ("yaml a json", "data-convert"),
            ("csv", "csv-json"),
            ("diff", "text-diff"),
            ("camel", "text-case"),
            ("duplicados", "lines"),
            ("dotenv", "env-convert"),
            ("composerize", "docker-compose"),
            ("404", "http-status"),
            ("subnet", "cidr"),
            ("curl", "curl-code"),
            ("cronómetro", "timer"),
            ("jq", "jsonpath"),
            ("bash", "escape"),
            ("youtube", "video-download"),
            ("abrir pdf", "pdf-view"),
            ("unir pdf", "pdf-merge"),
            ("dividir pdf", "pdf-pages"),
            ("jpg a pdf", "images-pdf"),
            ("pdf a jpg", "pdf-images"),
            ("comprimir pdf", "pdf-compress"),
            ("abrir excel", "sheet-view"),
            ("excel a csv", "sheet-view"),
            ("abrir word", "word-view"),
            #[cfg(any(target_os = "linux", windows))]
            ("traductor", "listener"),
            ("word a pdf", "office-pdf"),
            ("excel a pdf", "office-pdf"),
            ("zip", "archive"),
            ("renombrar", "rename"),
            ("liberar espacio", "disk-usage"),
            ("webp", "image-convert"),
            ("exif", "image-metadata"),
            ("airdrop", "send-files"),
            ("mi ip", "my-ip"),
            ("nmap", "network-scan"),
            ("postman", "http-client"),
            ("nslookup", "dns"),
            ("tracert", "ping"),
            ("telnet", "port-check"),
            ("wol", "wake-on-lan"),
        ] {
            assert_eq!(crate::fuzzy::search(TOOLS, query).first().map(|tool| tool.id), Some(id), "{query}");
        }
    }
}
