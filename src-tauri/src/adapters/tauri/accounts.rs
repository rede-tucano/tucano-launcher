use super::{payload, Empty};
use crate::{
    application::accounts::{self, DeviceInfo, Logins, Progress, SessionStatus, Snapshot},
    domain::{
        accounts::canonical,
        contracts::{PublicError, UInt},
    },
    infrastructure::store::Paths,
};
use serde::Deserialize;
use tauri::{ipc::Request, Manager, State, WebviewWindow};
use uuid::Uuid;

fn optional_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Uuid>, D::Error> {
    canonical(de).map(Some)
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Offline {
    revision: UInt,
    nick: String,
    #[serde(default, deserialize_with = "optional_id")]
    id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Change {
    revision: UInt,
    #[serde(deserialize_with = "canonical")]
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Refresh {
    #[serde(deserialize_with = "canonical")]
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Flow {
    #[serde(deserialize_with = "canonical")]
    flow_id: Uuid,
}

macro_rules! envelope {
    ($name:ident, $body:ident) => {
        #[derive(Deserialize)]
        #[serde(remote = "Self", deny_unknown_fields)]
        struct $name {
            request: $body,
        }
        crate::strict::json_objects!($name, $body);
    };
}
envelope!(OfflineRequest, Offline);
envelope!(ChangeRequest, Change);
envelope!(RefreshRequest, Refresh);
envelope!(FlowRequest, Flow);

#[tauri::command]
pub(crate) async fn list_accounts(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Snapshot, PublicError> {
    payload::<Empty>(&window, &request)?;
    let _guard = super::local()?;
    Paths::app(window.app_handle())?.run(accounts::list).await
}

#[tauri::command]
pub(crate) async fn save_offline_account(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Snapshot, PublicError> {
    let Offline { revision, nick, id } = payload::<OfflineRequest>(&window, &request)?.request;
    let _guard = super::local()?;
    Paths::app(window.app_handle())?
        .run(move |store| accounts::save_offline(store, revision, nick, id))
        .await
}

#[tauri::command]
pub(crate) async fn select_account(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Snapshot, PublicError> {
    let Change { revision, id } = payload::<ChangeRequest>(&window, &request)?.request;
    let _guard = super::local()?;
    Paths::app(window.app_handle())?
        .run(move |store| accounts::select(store, revision, id))
        .await
}

#[tauri::command]
pub(crate) async fn remove_account(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Snapshot, PublicError> {
    let Change { revision, id } = payload::<ChangeRequest>(&window, &request)?.request;
    let _guard = super::local()?;
    Paths::app(window.app_handle())?
        .run(move |store| accounts::remove(store, revision, id))
        .await
}

#[tauri::command]
pub(crate) async fn start_microsoft_login(
    window: WebviewWindow,
    request: Request<'_>,
    state: State<'_, Logins>,
) -> Result<DeviceInfo, PublicError> {
    payload::<Empty>(&window, &request)?;
    let paths = Paths::app(window.app_handle())?;
    let id = {
        let _guard = super::local()?;
        state.reserve().await
    };
    state.start(paths, id).await
}

#[tauri::command]
pub(crate) async fn microsoft_login_status(
    window: WebviewWindow,
    request: Request<'_>,
    state: State<'_, Logins>,
) -> Result<Progress, PublicError> {
    let flow = payload::<FlowRequest>(&window, &request)?.request;
    state.status(flow.flow_id).await
}

#[tauri::command]
pub(crate) async fn open_microsoft_login(
    window: WebviewWindow,
    request: Request<'_>,
    state: State<'_, Logins>,
) -> Result<(), PublicError> {
    let flow = payload::<FlowRequest>(&window, &request)?.request;
    state.open(flow.flow_id).await
}

#[tauri::command]
pub(crate) async fn cancel_microsoft_login(
    window: WebviewWindow,
    request: Request<'_>,
    state: State<'_, Logins>,
) -> Result<(), PublicError> {
    let flow = payload::<FlowRequest>(&window, &request)?.request;
    state.cancel(flow.flow_id).await
}

#[tauri::command]
pub(crate) async fn refresh_account(
    window: WebviewWindow,
    request: Request<'_>,
    state: State<'_, Logins>,
) -> Result<SessionStatus, PublicError> {
    let account = payload::<RefreshRequest>(&window, &request)?.request;
    state
        .refresh(Paths::app(window.app_handle())?, account.id)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    const ID: &str = "c365d870-3820-428f-a6df-51caa3fdc5ab";

    #[test]
    fn only_canonical_flow_ids_and_no_frontend_destination() {
        assert!(from_value::<FlowRequest>(json!({"request":{"flowId":ID}})).is_ok());
        for input in [
            json!({"request":{"flowId":ID, "url":"https://example.org"}}),
            json!({"request":{"flowId":ID}, "verificationUri":"https://example.org"}),
            json!({"request":{"flow_id":ID}}),
            json!({"request":{"flowId":ID.to_uppercase()}}),
            json!({"request":{"flowId":ID.replace('-', "")}}),
            json!({"request":[ID]}),
            json!([{"flowId":ID}]),
        ] {
            assert!(from_value::<FlowRequest>(input).is_err());
        }
        assert!(from_value::<Empty>(json!({"url":"https://example.org"})).is_err());
    }

    #[test]
    fn offline_creation_allows_absence_but_not_null_or_extra_fields() {
        for body in [
            json!({"revision":0,"nick":"Alex"}),
            json!({"revision":1,"nick":"Alex","id":ID}),
        ] {
            assert!(from_value::<OfflineRequest>(json!({"request":body})).is_ok());
        }
        for body in [
            json!({"revision":0,"nick":"Alex","id":null}),
            json!({"revision":0,"nick":"Alex","id":"invalid"}),
            json!({"revision":0,"nick":"Alex","ownsJava":true}),
            json!({"revision":-1,"nick":"Alex"}),
            json!({"nick":"Alex"}),
            json!([0, "Alex"]),
        ] {
            assert!(from_value::<OfflineRequest>(json!({"request":body})).is_err());
        }
    }

    #[test]
    fn refresh_and_selection_have_distinct_request_shapes() {
        let select = json!({"request":{"revision":2,"id":ID}});
        let refresh = json!({"request":{"id":ID}});
        assert!(from_value::<ChangeRequest>(select.clone()).is_ok());
        assert!(from_value::<ChangeRequest>(refresh.clone()).is_err());
        assert!(from_value::<RefreshRequest>(refresh).is_ok());
        assert!(from_value::<RefreshRequest>(select).is_err());
        assert!(
            from_value::<RefreshRequest>(json!({"request":{"id":ID,"refreshToken":"bad"}}))
                .is_err()
        );
    }
}
