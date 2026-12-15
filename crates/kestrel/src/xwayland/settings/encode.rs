use std::collections::BTreeMap;

const LSB_FIRST: u8 = 0;
const INTEGER: u8 = 0;
const STRING: u8 = 1;

#[derive(Clone, PartialEq)]
pub(crate) enum Value {
    Integer(i32),
    Text(String),
}

#[derive(Default)]
pub(crate) struct Published {
    serial: u32,
    settings: BTreeMap<&'static str, (Value, u32)>,
}

impl Published {
    pub(super) fn update(&mut self, settings: Vec<(&'static str, Value)>) -> Option<Vec<u8>> {
        let serial = self.serial + 1;
        let mut changed = self.settings.is_empty();
        for (name, value) in settings {
            match self.settings.get(name) {
                Some((known, _)) if *known == value => {}
                _ => {
                    self.settings.insert(name, (value, serial));
                    changed = true;
                }
            }
        }
        if !changed {
            return None;
        }
        self.serial = serial;
        Some(self.encode())
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![LSB_FIRST, 0, 0, 0];
        bytes.extend(self.serial.to_le_bytes());
        bytes.extend((self.settings.len() as u32).to_le_bytes());
        for (name, (value, changed)) in &self.settings {
            let kind = match value {
                Value::Integer(_) => INTEGER,
                Value::Text(_) => STRING,
            };
            bytes.extend([kind, 0]);
            bytes.extend((name.len() as u16).to_le_bytes());
            padded(&mut bytes, name.as_bytes());
            bytes.extend(changed.to_le_bytes());
            match value {
                Value::Integer(number) => bytes.extend(number.to_le_bytes()),
                Value::Text(text) => {
                    bytes.extend((text.len() as u32).to_le_bytes());
                    padded(&mut bytes, text.as_bytes());
                }
            }
        }
        bytes
    }
}

fn padded(bytes: &mut Vec<u8>, data: &[u8]) {
    bytes.extend(data);
    bytes.resize(bytes.len().next_multiple_of(4), 0);
}
