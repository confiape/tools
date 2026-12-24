/// Collects what was lost, assumed or not understood, keeping only the first
/// messages of each kind and never repeating one.
#[derive(Default)]
pub struct Warnings {
    kinds: Vec<Kind>,
}

struct Kind {
    name: &'static str,
    messages: Vec<String>,
    extra: usize,
}

const PER_KIND: usize = 3;

impl Warnings {
    pub fn add(&mut self, kind: &'static str, message: impl Into<String>) {
        let message = message.into();
        let at = self.kinds.iter().position(|known| known.name == kind).unwrap_or_else(|| {
            self.kinds.push(Kind { name: kind, messages: Vec::new(), extra: 0 });
            self.kinds.len() - 1
        });
        let known = &mut self.kinds[at];
        if known.messages.contains(&message) {
            return;
        }
        if known.messages.len() < PER_KIND {
            known.messages.push(message);
        } else {
            known.extra += 1;
        }
    }

    pub fn into_messages(self) -> Vec<String> {
        let mut out = Vec::new();
        for kind in self.kinds {
            out.extend(kind.messages);
            if kind.extra > 0 {
                out.push(format!("… y {} más como el anterior", kind.extra));
            }
        }
        out
    }
}
