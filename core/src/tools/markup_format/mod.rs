mod html;

use std::sync::LazyLock;

use regex::Regex;

use crate::ui::Ui;
use crate::xml::{self, Element, Kind, Node};
use crate::{Result, js};
pub use html::format_html;

/// Text or CDATA next to other nodes, or xml:space: any added blank would be content.
fn is_verbatim(element: &Element) -> bool {
    element.attributes.iter().any(|attribute| attribute.name == "xml:space" && attribute.raw == "preserve")
        || element.children.iter().all(|child| child.is(Kind::Text))
        || element.children.iter().any(|child| match child {
            Node::Raw { kind: Kind::Text, raw, .. } => !xml::is_blank(raw),
            child => child.is(Kind::Cdata),
        })
}

/// Rewrites the blanks between tags. Elements with text stay exactly as
/// written. Without a unit, everything goes on one line.
pub fn format_xml(source: &str, unit: Option<&str>) -> Result<String> {
    let mut out = String::new();
    for node in &xml::parse(source)?.nodes {
        write(source, node, unit, 0, &mut out);
    }
    Ok(out)
}

fn write(source: &str, node: &Node, unit: Option<&str>, depth: usize, out: &mut String) {
    let pad = |out: &mut String| out.push_str(&unit.unwrap_or_default().repeat(depth));
    let end = |out: &mut String| out.push_str(if unit.is_some() { "\n" } else { "" });
    let element = match node {
        Node::Element(element) => element,
        Node::Raw { kind: Kind::Text, .. } => return,
        Node::Raw { raw, .. } => {
            pad(out);
            out.push_str(raw);
            return end(out);
        }
    };
    pad(out);
    out.push('<');
    out.push_str(element.name);
    for attribute in &element.attributes {
        let quote = attribute.quote;
        out.push_str(&format!(" {}={quote}{}{quote}", attribute.name, attribute.raw));
    }
    match element.children.first() {
        None => out.push_str("/>"),
        Some(first) if is_verbatim(element) => {
            out.push('>');
            out.push_str(&source[first.start()..element.end]);
        }
        Some(_) => {
            out.push('>');
            end(out);
            for child in &element.children {
                write(source, child, unit, depth + 1, out);
            }
            pad(out);
            out.push_str(&format!("</{}>", element.name));
        }
    }
    end(out);
}

const XML_NOTE: &str = "Comprueba que el XML esté bien formado. Cambia los espacios entre etiquetas; los elementos con texto quedan como estaban. Un programa que tenga en cuenta esos espacios notará la diferencia.";
const HTML_NOTE: &str = "Los espacios pueden cambiar cómo se ve una página. Aquí no se agregan ni se quitan entre texto y etiquetas en línea, y pre, textarea, script y style quedan intactos. Si tu CSS cambia display o white-space, revisa el resultado. No corrige errores del HTML.";

pub fn show(ui: &mut Ui) {
    static VISIBLE_SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)white-space(?:-collapse)?\s*:|contenteditable").unwrap());
    let (is_xml, unit, minify) = ui.flow(|ui| {
        let is_xml = ui.segmented("language", "Lenguaje", &["XML", "HTML"]) == 0;
        let unit = ["  ", "    ", "\t"][ui.labelled("indent", "Sangría", &["2", "4", "Tab"])];
        (is_xml, unit, is_xml && ui.check("minify", "Minificar", false))
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) {
        Ok(String::new())
    } else if is_xml {
        format_xml(&source, (!minify).then_some(unit))
    } else {
        format_html(&source, unit)
    };
    match &result {
        Err(error) => {
            ui.error(error, "source");
        }
        Ok(_) if !is_xml && VISIBLE_SPACES.is_match(&source) => {
            ui.warnings(vec!["Usa white-space o contenteditable: ahí los espacios sí se ven, y el resultado puede mostrarse distinto".into()]);
        }
        Ok(_) => {}
    }
    ui.split(|ui| {
        let placeholder = if is_xml { "<a><b>1</b></a>" } else { "<ul><li>uno</li><li>dos</li></ul>" };
        ui.panel("source", "Entrada").lines(18).invalid(result.is_err()).placeholder(placeholder);
        ui.output("Resultado", result.unwrap_or_default()).lines(18);
    });
    ui.note(if is_xml { XML_NOTE } else { HTML_NOTE });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Driver;

    fn xml(source: &str) -> String {
        format_xml(source, Some("  ")).unwrap()
    }

    #[test]
    fn indents_elements_and_leaves_text_alone() {
        assert_eq!(
            xml(r#"<?xml version="1.0"?><!-- c --><a  x = "1"   y='"'><b>  t &amp; </b><c></c><d/><e><f>1</f></e></a>"#),
            "<?xml version=\"1.0\"?>\n<!-- c -->\n<a x=\"1\" y='\"'>\n  <b>  t &amp; </b>\n  <c/>\n  <d/>\n  <e>\n    <f>1</f>\n  </e>\n</a>\n"
        );
    }

    #[test]
    fn does_not_touch_mixed_content_cdata_blanks_alone_or_xml_space() {
        for inner in ["<p>hola <b>a</b> <i>b</i></p>", "<p><![CDATA[ x\n ]]> </p>", "<p> </p>", r#"<p xml:space="preserve"> <b/> </p>"#] {
            assert_eq!(xml(&format!("<a>{inner}</a>")), format!("<a>\n  {inner}\n</a>\n"));
            assert_eq!(format_xml(&format!("<a>\n{inner}\n</a>"), None).unwrap(), format!("<a>{inner}</a>"));
        }
    }

    #[test]
    fn is_stable_and_minifying_undoes_it() {
        let source = r#"<a><b k="v"><c>1</c><!-- x --><c>2</c></b><d>t</d></a>"#;
        assert_eq!(xml(&xml(source)), xml(source));
        assert_eq!(format_xml(&xml(source), None).unwrap(), source);
    }

    #[test]
    fn reports_errors() {
        assert!(format_xml("<a>\n<b></a>", None).unwrap_err().message.starts_with("Línea 2, columna 4"));
    }

    #[test]
    fn warns_when_the_blanks_are_visible() {
        let mut tool = Driver::new(show);
        tool.type_in("source", "<p contenteditable>x</p>").choose("indent", 2);
        assert!(tool.error().unwrap().contains("contenteditable"));
        tool.choose("language", 1);
        assert_eq!(tool.output("Resultado"), "<p contenteditable>x</p>\n");
        assert!(tool.view.find("warnings:Avisos").is_some());
        assert!(tool.view.find("minify").is_none());
    }
}
