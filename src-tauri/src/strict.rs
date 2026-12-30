// O derive de Serde também aceita tuplas para structs. Usamos o derive remoto
// só depois de exigir um mapa, sem materializar Value nem perder chaves repetidas.
macro_rules! json_objects {
    ($($ty:ident),+ $(,)?) => {$(
        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                struct Object;
                impl<'de> serde::de::Visitor<'de> for Object {
                    type Value = $ty;

                    fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        fmt.write_str("objeto JSON")
                    }

                    fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<$ty, M::Error> {
                        $ty::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    }
                }
                de.deserialize_map(Object)
            }
        }
    )+};
}

// Enums sem conteúdo devem vir como texto, nunca como {"variante": null}.
macro_rules! json_strings {
    ($($ty:ident),+ $(,)?) => {$(
        impl<'de> serde::Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
                let text = <String as serde::Deserialize>::deserialize(de)?;
                $ty::deserialize(serde::de::value::StringDeserializer::new(text))
            }
        }
    )+};
}

macro_rules! serialize_remote {
    ($($ty:ident),+ $(,)?) => {$(
        impl serde::Serialize for $ty {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                $ty::serialize(self, serializer)
            }
        }
    )+};
}

pub(crate) use {json_objects, json_strings, serialize_remote};

pub(crate) fn bounded(value: &serde_json::Value, depth: usize) -> bool {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            depth > 0
                && map.len() <= 16
                && map
                    .iter()
                    .all(|(k, v)| k.len() <= 64 && bounded(v, depth - 1))
        }
        Value::Array(items) => {
            depth > 0 && items.len() <= 16 && items.iter().all(|v| bounded(v, depth - 1))
        }
        Value::String(s) => s.len() <= 256,
        _ => true,
    }
}
