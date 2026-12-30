use super::contracts::{Nickname, PublicError, SchemaV1, Settings, UInt};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "lowercase")]
pub enum Kind {
    Offline,
    Microsoft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case")]
pub enum Status {
    Ready,
    NeedsReauth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Account {
    #[serde(deserialize_with = "canonical")]
    pub id: Uuid,
    pub kind: Kind,
    pub nick: Nickname,
    #[serde(deserialize_with = "canonical")]
    pub uuid: Uuid,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub owns_java: Option<bool>,
    pub status: Status,
    pub created_at: UInt,
    pub updated_at: UInt,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
pub struct Registry {
    pub schema_version: SchemaV1,
    pub accounts: Vec<Account>,
}

crate::strict::json_objects!(Account, Registry);
crate::strict::json_strings!(Kind, Status);
crate::strict::serialize_remote!(Account, Registry, Kind, Status);

pub(crate) fn canonical<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Uuid, D::Error> {
    let s = String::deserialize(de)?;
    Uuid::parse_str(&s)
        .ok()
        .filter(|id| id.to_string() == s && id.get_variant() == uuid::Variant::RFC4122)
        .ok_or_else(|| serde::de::Error::custom("UUID inválido"))
}

// Java UUID.nameUUIDFromBytes não inclui os 16 bytes de namespace de Uuid::new_v3.
fn offline_uuid(nick: &Nickname) -> Uuid {
    let digest = Md5::new()
        .chain_update(b"OfflinePlayer:")
        .chain_update(nick.as_str())
        .finalize();
    uuid::Builder::from_md5_bytes(digest.into()).into_uuid()
}

pub(crate) fn nickname(raw: &str) -> Result<Nickname, PublicError> {
    serde_json::from_value(raw.trim().into()).map_err(|_| {
        PublicError::permanent(
            "invalidNickname",
            "Use de 3 a 16 letras, números ou _ no nome.",
        )
    })
}

pub(crate) fn missing() -> PublicError {
    PublicError::permanent("accountNotFound", "Conta não encontrada. Atualize a lista.")
}

impl Registry {
    pub(crate) fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        let mut profiles = std::collections::HashSet::new();
        self.accounts.iter().all(|a| {
            ids.insert(a.id)
                && u64::from(&a.created_at) <= u64::from(&a.updated_at)
                && match a.kind {
                    Kind::Offline => {
                        a.id == a.uuid
                            && a.uuid == offline_uuid(&a.nick)
                            && a.owns_java.is_none()
                            && a.status == Status::Ready
                            && names.insert(a.nick.as_str().to_ascii_lowercase())
                    }
                    Kind::Microsoft => {
                        a.owns_java == Some(true)
                            && a.id.get_version_num() == 4
                            && a.uuid.get_version_num() == 4
                            && profiles.insert(a.uuid)
                    }
                }
        })
    }
    pub(crate) fn active(&self, s: &Settings) -> Option<Uuid> {
        let id = s.selected_account_id.as_ref()?.as_str();
        self.accounts
            .iter()
            .find(|a| a.id.to_string() == id)
            .map(|a| a.id)
    }
    pub(crate) fn find(&self, id: Uuid) -> Result<&Account, PublicError> {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(missing)
    }
    pub(crate) fn offline(
        &mut self,
        id: Option<Uuid>,
        nick: Nickname,
        now: UInt,
    ) -> Result<Uuid, PublicError> {
        if self.accounts.iter().any(|a| {
            a.kind == Kind::Offline
                && Some(a.id) != id
                && a.nick.as_str().eq_ignore_ascii_case(nick.as_str())
        }) {
            return Err(PublicError::permanent(
                "duplicateNickname",
                "Já existe uma conta offline com esse nome.",
            ));
        }
        let uuid = offline_uuid(&nick);
        let mut account = Account {
            id: uuid,
            kind: Kind::Offline,
            nick,
            uuid,
            owns_java: None,
            status: Status::Ready,
            created_at: now.clone(),
            updated_at: now,
        };
        if let Some(old) = id {
            let target = self
                .accounts
                .iter_mut()
                .find(|a| a.id == old && a.kind == Kind::Offline)
                .ok_or_else(missing)?;
            account.created_at = target.created_at.clone();
            *target = account;
        } else {
            self.accounts.push(account);
        }
        Ok(uuid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn java_vector_and_validation() {
        let steve = nickname(" Steve ").unwrap();
        assert_eq!(
            offline_uuid(&steve).to_string(),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );
        for raw in ["ab", "ábc", "a b", "aaaaaaaaaaaaaaaaa"] {
            assert!(nickname(raw).is_err());
        }
    }
}
