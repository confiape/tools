use crate::js;
use crate::json::{self, Format, Indent};
use crate::ui::Ui;

pub fn show(ui: &mut Ui) {
    let format = ui.flow(|ui| {
        let minify = ui.segmented("mode", "Modo", &["Formatear", "Minificar"]) == 1;
        let indent = if minify { 0 } else { ui.labelled("indent", "Sangría", &Indent::LABELS) };
        let sort_keys = ui.check("sort", "Ordenar claves", false);
        Format { indent: Indent::from_choice(indent), minify, sort_keys }
    });
    let source = ui.text("source");
    let result = if js::is_blank(&source) { Ok(String::new()) } else { json::parse(&source).map(|node| json::stringify(&node, format)) };
    match &result {
        Err(error) => {
            ui.error(error, "source");
        }
        Ok(text) if !text.is_empty() => ui.success("JSON válido"),
        Ok(_) => {}
    }
    ui.split(|ui| {
        ui.panel("source", "Entrada").lines(18).invalid(result.is_err()).placeholder(r#"{"clave": "valor"}"#);
        ui.output("Resultado", result.unwrap_or_default()).lines(18);
    });
}

#[cfg(test)]
mod tests {
    use crate::ui::Driver;

    #[test]
    fn formats_minifies_and_points_at_errors() {
        let mut tool = Driver::new(super::show);
        tool.type_in("source", r#"{"b":1,"a":[]}"#);
        assert_eq!(tool.output("Resultado"), "{\n  \"b\": 1,\n  \"a\": []\n}");
        tool.check("sort", true).choose("indent", 2);
        assert_eq!(tool.output("Resultado"), "{\n\t\"a\": [],\n\t\"b\": 1\n}");
        tool.choose("mode", 1);
        assert_eq!(tool.output("Resultado"), r#"{"a":[],"b":1}"#);
        assert!(tool.view.find("indent").is_none());
        tool.type_in("source", "[1,]");
        let error = tool.view.find("error").unwrap();
        assert_eq!((error.offset, &*error.target), (Some(2), "source"));
        assert_eq!(tool.output("Resultado"), "");
    }
}
