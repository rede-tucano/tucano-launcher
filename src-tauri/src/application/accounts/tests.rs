use super::*;
use std::fs;

fn session(uuid: Uuid) -> Session {
    Session {
        uuid,
        nick: "TestPlayer".into(),
        access_token: Zeroizing::new("fixture-mc-secret".into()),
        refresh_token: Zeroizing::new("fixture-ms-secret".into()),
        expires_at: now().unwrap() + 3600,
    }
}

#[tokio::test]
async fn refresh_releases_writer_during_http_and_rejects_account_switch() -> Result<()> {
    let root = tempfile::tempdir().map_err(unavailable)?;
    let paths = Paths::from(root.path());
    let uuid = Uuid::new_v4();
    let mut expired = session(uuid);
    expired.expires_at = now()?;
    paths.with(|store| login(store, expired))?;
    let snapshot = paths.with(list)?;
    let id = snapshot.active_account_id.ok_or_else(missing)?;
    let state = Logins::default();
    let response = state
        .renew_with(&paths, id, async |token| {
            assert_eq!(token, "fixture-ms-secret");
            assert!(state.write.try_lock().is_ok());
            assert_eq!(
                state.renew(&paths, id).await.unwrap_err().code,
                "preferencesBusy"
            );
            paths.with(|store| {
                save_offline(store, snapshot.settings_revision, "Alex".into(), None)
            })?;
            let mut late = session(uuid);
            late.refresh_token = Zeroizing::new("discard-me".into());
            Ok(late)
        })
        .await;
    assert_eq!(response.unwrap_err().code, "revisionConflict");
    paths.with(|store| {
        assert_ne!(list(store)?.active_account_id, Some(id));
        assert_eq!(
            store
                .vault()?
                .get(id)
                .ok_or_else(missing)?
                .refresh_token
                .as_str(),
            "fixture-ms-secret"
        );
        Ok(())
    })
}

#[tokio::test]
async fn delete_all_local_data_cancels_login_and_invalidates_late_refresh() -> Result<()> {
    let root = tempfile::tempdir().map_err(unavailable)?;
    let paths = Paths::from(root.path());
    let uuid = Uuid::new_v4();
    let mut expired = session(uuid);
    expired.expires_at = now()?;
    paths.with(|store| login(store, expired))?;
    let id = paths.with(list)?.active_account_id.ok_or_else(missing)?;
    let state = Logins::default();
    let flow = state.reserve().await;
    let cancelled = state.activate(flow, String::new()).await?;
    let profile = crate::infrastructure::store::directory(&paths.local).map_err(unavailable)?;
    let response = state
        .renew_with(&paths, id, async |_| {
            fs::write(profile.join("accounts.commit"), b"broken").map_err(unavailable)?;
            fs::write(paths.data.join("tokens.pending"), b"broken").map_err(unavailable)?;
            state.delete_all_local_data(&paths).await?;
            Ok(session(uuid))
        })
        .await;
    assert_eq!(response.unwrap_err().code, "MICROSOFT_REAUTH");
    assert!(cancelled.await.is_err());
    assert!(state.status(flow).await.is_err());
    for file in [
        profile.join("settings.json"),
        profile.join("accounts.commit"),
        paths.data.join("accounts.json"),
        paths.data.join("tokens.bin"),
        paths.data.join("tokens.pending"),
    ] {
        assert!(!file.try_exists().map_err(unavailable)?);
    }
    state.delete_all_local_data(&paths).await?;
    assert!(paths.with(list)?.accounts.is_empty());
    Ok(())
}

#[tokio::test]
async fn offline_roundtrip_switch_edit_remove_and_conflicts() -> Result<()> {
    let root = tempfile::tempdir().unwrap();
    let p = Paths::from(root.path());
    let a = p.with(|s| save_offline(s, UInt::ZERO, "  Steve ".into(), None))?;
    let id = a.active_account_id.unwrap();
    assert_eq!(a.accounts[0].nick.as_str(), "Steve");
    let error = p
        .with(|s| save_offline(s, a.settings_revision.clone(), "sTeVe".into(), None))
        .err()
        .unwrap();
    assert_eq!(error.code, "duplicateNickname");
    let b = p.with(|s| save_offline(s, a.settings_revision, "Alex".into(), None))?;
    let c = p.with(|s| select(s, b.settings_revision, id))?;
    assert_eq!(c.accounts[0].id, id);
    let d = p.with(|s| save_offline(s, c.settings_revision, "SteveNew".into(), Some(id)))?;
    assert_ne!(d.active_account_id, Some(id));
    let e = p.with(|s| remove(s, d.settings_revision, d.active_account_id.unwrap()))?;
    assert_eq!(e.active_account_id, b.active_account_id);
    let auth = Logins::default().launch_auth(&p).await?;
    assert!(auth.access_token.is_none());
    assert_eq!(auth.nick.as_str(), "Alex");
    p.with(|s| {
        assert_eq!(s.settings.offline_history.len(), 1);
        assert_eq!(s.settings.offline_history[0].as_str(), "Alex");
        let empty = remove(s, e.settings_revision, e.accounts[0].id)?;
        assert!(empty.active_account_id.is_none());
        assert!(s.settings.offline_history.is_empty());
        Ok(())
    })
}

#[tokio::test]
async fn launch_auth_is_internal_and_logout_wins_over_late_refresh() -> Result<()> {
    let root = tempfile::tempdir().unwrap();
    let p = Paths::from(root.path());
    let uuid = Uuid::new_v4();
    p.with(|s| login(s, session(uuid)))?;
    let state = Logins::default();
    let a = p.with(list)?;
    let id = a.active_account_id.unwrap();
    assert!(!serde_json::to_string(&a).unwrap().contains("fixture-"));
    for file in [
        p.data.join("accounts.json"),
        p.data.join("tokens.bin"),
        crate::infrastructure::store::directory(&p.local)
            .unwrap()
            .join("settings.json"),
    ] {
        assert!(!String::from_utf8_lossy(&fs::read(file).unwrap()).contains("fixture-"));
    }
    let auth = state.launch_auth(&p).await?;
    assert_eq!(auth.uuid, uuid);
    assert_eq!(auth.access_token.unwrap().as_str(), "fixture-mc-secret");
    p.with(|s| {
        let mut rotated = session(uuid);
        rotated.refresh_token = Zeroizing::new("fixture-rotated".into());
        finish_refresh(s, id, "fixture-ms-secret", Ok(rotated))?;
        assert!(finish_refresh(s, id, "fixture-ms-secret", Ok(session(uuid))).is_err());
        let b = list(s)?;
        assert!(remove(s, b.settings_revision, id)?.accounts.is_empty());
        assert!(finish_refresh(s, id, "fixture-rotated", Ok(session(uuid))).is_err());
        assert!(s.vault()?.get(id).is_none());
        Ok(())
    })?;
    assert!(state.launch_auth(&p).await.is_err());
    Ok(())
}

#[tokio::test]
async fn mismatched_public_identity_and_tampered_vault_fail_closed() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let p = Paths::from(dir.path());
    let uuid = Uuid::new_v4();
    p.with(|s| login(s, session(uuid)))?;
    let state = Logins::default();
    let json = p.data.join("accounts.json");
    let original = fs::read_to_string(&json).unwrap();
    for forged in [
        original.replace("TestPlayer", "OtherName"),
        original.replace(&uuid.to_string(), &Uuid::new_v4().to_string()),
    ] {
        fs::write(&json, forged).unwrap();
        assert_eq!(p.with(list)?.accounts[0].status, Status::NeedsReauth);
        assert!(state.launch_auth(&p).await.is_err());
    }
    fs::write(&json, original).unwrap();
    let vault = p.data.join("tokens.bin");
    let mut corrupt = fs::read(&vault).unwrap();
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&vault, &corrupt).unwrap();
    let a = p.with(list)?;
    assert_eq!(a.accounts[0].status, Status::NeedsReauth);
    assert!(p.with(|s| login(s, session(uuid))).is_err());
    p.with(|s| save_offline(s, a.settings_revision, "Steve".into(), None))?;
    assert_eq!(fs::read(vault).unwrap(), corrupt);
    Ok(())
}

#[test]
fn invalid_grant_revokes_token_transient_failure_does_not() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let p = Paths::from(dir.path());
    p.with(|s| {
        login(s, session(Uuid::new_v4()))?;
        let id = list(s)?.active_account_id.unwrap();
        assert!(finish_refresh(s, id, "fixture-ms-secret", Err(unavailable(()))).is_err());
        assert!(s.vault()?.get(id).is_some());
        assert_eq!(
            finish_refresh(s, id, "fixture-ms-secret", Err(reauth()))?,
            Status::NeedsReauth
        );
        assert!(s.vault()?.get(id).is_none());
        Ok(())
    })
}

#[tokio::test]
async fn stale_start_cannot_replace_new_login_and_cancel_signals_polling() -> Result<()> {
    let logins = Logins::default();
    let first = logins.reserve().await;
    let second = logins.reserve().await;
    let rx = logins
        .activate(second, "https://microsoft.com/link".into())
        .await?;
    assert!(logins.activate(first, String::new()).await.is_err());
    assert!(logins.cancel(first).await.is_err());
    assert_eq!(logins.status(second).await?.status, "pending");
    logins.cancel(second).await?;
    rx.await.unwrap();
    assert_eq!(logins.status(second).await?.status, "cancelled");
    assert!(logins.open(second).await.is_err());
    Ok(())
}
