use crate::catalog::Catalog;
use crate::rules::ItemId;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn assoc_xml(cat: &Catalog, assoc: &[(String, ItemId)]) -> (String, Vec<String>) {
    let mut xml =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<DefaultAssociations>\r\n");
    let mut manual = Vec::new();
    for (key, owner) in assoc {
        let app = cat.apps.iter().find(|a| &a.id == owner);
        let name = app.map_or(owner.as_str(), |a| a.name.as_str());
        match app.and_then(|a| a.assoc.get(key)) {
            Some(prog_id) => xml.push_str(&format!(
                "  <Association Identifier=\"{}\" ProgId=\"{}\" ApplicationName=\"{}\" />\r\n",
                escape(key),
                escape(prog_id),
                escape(name)
            )),
            None => manual.push(format!(
                "Comprueba que {key} abre con {name}. Si no: Configuración › Aplicaciones › Aplicaciones predeterminadas › {name}."
            )),
        }
    }
    xml.push_str("</DefaultAssociations>\r\n");
    (xml, manual)
}
