//! The tools that can be used from a terminal, and what their screens do not tell.

use super::{Input, Output, Terminal};
use crate::registry::{TOOLS as ALL, Tool};

/// Tools of text, data and encoding that stay out, with the reason.
pub const LEFT_OUT: &[(&str, &str)] = &[("markdown", "muestra el documento con su formato, y en la terminal no hay dónde dibujarlo")];

pub static TOOLS: &[Terminal] = &[
    new("json-pretty"),
    new("data-convert"),
    new("csv-json"),
    new("jsonpath"),
    Terminal { notices: &["problems"], ..new("yaml-validate") },
    new("markup-format"),
    Terminal {
        input: Input::Each(&["left", "right"]),
        // The whole comparison. What is on the screen is only a part.
        output: Output::Items(&["patch"]),
        hidden: &["everything"],
        ..new("text-diff")
    },
    Terminal { output: Output::Rows { option: "style", label: "Estilo del resultado" }, ..new("text-case") },
    Terminal {
        names: &[("order", &["ninguno", "alfabetico", "codigo", "numero", "longitud", "inverso"])],
        ..new("lines")
    },
    Terminal { numbers: &[("limit", 4)], notices: &["note"], ..new("slug") },
    Terminal { input: Input::First(&["markdown"]), run: Some(("importing", "import")), ..new("markdown-table") },
    Terminal {
        input: Input::First(&["text", "encoded", "file"]),
        // The exact bytes, which may not be text.
        output: Output::Items(&["save:", "out:"]),
        ..new("base64")
    },
    Terminal { output: Output::Items(&["out:", "parts"]), ..new("url") },
    new("escape"),
    Terminal {
        input: Input::Views(&[("texto", "text"), ("hex", "hex"), ("binario", "binary")]),
        ..new("hex-text")
    },
    Terminal { names: &[("style", &["utf16", "codepoint"])], ..new("unicode-escape") },
    Terminal { names: &[("style", &["minimo", "con-nombre", "decimal", "hex"])], ..new("html-entities") },
    Terminal { notices: &["note"], ..new("base32-58") },
    Terminal { notices: &["decimal", "rounded"], ..new("calculator") },
];

/// What most of the tools need.
const fn new(id: &str) -> Terminal {
    Terminal {
        tool: tool(id),
        input: Input::First(&["source"]),
        output: Output::Items(&["out:"]),
        run: None,
        notices: &[],
        hidden: &[],
        names: &[],
        numbers: &[],
    }
}

/// Only runs while compiling, and copies the entry: a reference to the registry would bring every
/// tool into the program, with the ones for video, PDF and the network.
const fn tool(id: &str) -> Tool {
    let mut at = 0;
    while at < ALL.len() {
        if is_same(ALL[at].id, id) {
            return ALL[at];
        }
        at += 1;
    }
    panic!("the tool is not in the registry");
}

const fn is_same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

/// Every id of the registry, also without its tools.
static IDS: [&str; ALL.len()] = {
    let mut ids = [""; ALL.len()];
    let mut at = 0;
    while at < ids.len() {
        ids[at] = ALL[at].id;
        at += 1;
    }
    ids
};

pub fn find(id: &str) -> Option<&'static Terminal> {
    TOOLS.iter().find(|known| known.tool.id == id)
}

/// Why a tool cannot be used here, or that there is no such tool.
pub fn missing(id: &str) -> String {
    match LEFT_OUT.iter().find(|(known, _)| *known == id) {
        Some((_, reason)) => format!("«{id}» solo está en la ventana: {reason}"),
        None if IDS.contains(&id) => format!("«{id}» todavía no se puede usar desde la terminal, solo en la ventana"),
        None => format!("no existe la herramienta «{id}». «tools list» muestra las que hay"),
    }
}
