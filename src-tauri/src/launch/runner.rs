use super::{
    crash::{self, Crash},
    install, servers, OnLaunch, Preferences, Preset, Resolution,
};
use crate::{
    application::accounts::{LaunchAuth, Logins},
    domain::contracts::{LaunchStage, PublicError},
    infrastructure::{
        config,
        store::{pin_directory, unavailable, Paths},
        PROFILE_ID,
    },
    jobs::{error, Job, Registry},
    memory, runtime, sync,
};
use serde::Serialize;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager};
use tokio::{process::Command, sync::oneshot};

pub(crate) struct Instance {
    pub dir: PathBuf,
    _pins: [File; 3],
}
impl Instance {
    pub fn open(data: &Path) -> Result<Self, PublicError> {
        let parent = data.join("instances");
        let dir = parent.join(PROFILE_ID);
        let pins = [
            pin_directory(data, true).map_err(unavailable)?,
            pin_directory(&parent, true).map_err(unavailable)?,
            pin_directory(&dir, true).map_err(unavailable)?,
        ];
        Ok(Self { dir, _pins: pins })
    }
}
#[derive(Default)]
struct Process {
    pid: Option<u32>,
    stop: Option<oneshot::Sender<()>>,
    crash: Option<Crash>,
    close: bool,
}
#[derive(Default)]
pub(crate) struct Game(Mutex<Process>);
#[derive(Serialize)]
pub(crate) struct Status {
    state: &'static str,
    pid: Option<u32>,
    crash: Option<Crash>,
}
impl Game {
    fn lock(&self) -> std::sync::MutexGuard<'_, Process> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn status(&self) -> Status {
        let p = self.lock();
        Status {
            state: if p.pid.is_some() {
                "running"
            } else if p.crash.is_some() {
                "crashed"
            } else {
                "idle"
            },
            pid: p.pid,
            crash: p.crash.clone(),
        }
    }
    fn finish(&self, crash: Option<Crash>) -> bool {
        let mut p = self.lock();
        let close = p.close && crash.is_none();
        *p = Process {
            crash,
            ..Process::default()
        };
        close
    }
    pub fn stop(&self) {
        if let Some(tx) = self.lock().stop.take() {
            let _ = tx.send(());
        }
    }
    pub fn close_requested(&self) -> bool {
        let mut p = self.lock();
        p.close = p.pid.is_some();
        p.close
    }
}

// Never release the instance on a stop request or a transient wait error.
async fn wait_for_exit(
    child: &mut tokio::process::Child,
    mut stop: oneshot::Receiver<()>,
) -> Option<std::process::ExitStatus> {
    let mut requested = false;
    loop {
        tokio::select! {
            result = child.wait() => match result {
                Ok(status) => return (!requested).then_some(status),
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
            },
            _ = &mut stop, if !requested => {
                requested = true;
                let _ = child.start_kill();
            }
        }
    }
}

fn options(
    p: &Preferences,
    heap_mib: u64,
    addr: &str,
) -> Result<(Vec<String>, Vec<String>), PublicError> {
    if !crate::slp::valid_address(addr) {
        return Err(error("serverAddress", "Endereço de servidor inválido."));
    }
    let mut vm = vec![
        "-Xms1G".to_owned(),
        if heap_mib.is_multiple_of(1024) {
            format!("-Xmx{}G", heap_mib / 1024)
        } else {
            format!("-Xmx{heap_mib}M")
        },
        "-XX:+UseG1GC".to_owned(),
        "-Dfile.encoding=UTF-8".to_owned(),
    ];
    if matches!(p.jvm_preset, Preset::CobblemonOptimized) {
        vm.extend(
            [
                "-XX:+ParallelRefProcEnabled",
                "-XX:MaxGCPauseMillis=200",
                "-XX:G1ReservePercent=20",
                "-XX:InitiatingHeapOccupancyPercent=15",
                "-XX:+DisableExplicitGC",
            ]
            .map(str::to_owned),
        );
    }
    let mut args = match p.resolution {
        Resolution::Default => vec![],
        Resolution::Hd => vec!["--width", "1280", "--height", "720"],
        Resolution::FullHd => vec!["--width", "1920", "--height", "1080"],
        Resolution::Fullscreen => vec!["--fullscreen"],
    };
    if p.quick_play {
        args.extend(["--quickPlayMultiplayer", addr]);
    }
    Ok((vm, args.into_iter().map(str::to_owned).collect()))
}

fn command(
    java: &Path,
    instance: &Path,
    game: &install::Installation,
    auth: &LaunchAuth,
    vm: Vec<String>,
    args: Vec<String>,
) -> Command {
    let mut cmd = Command::new(java);
    cmd.current_dir(instance).kill_on_drop(true);
    for name in [
        "_JAVA_OPTIONS",
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "CLASSPATH",
        "TAURI_SIGNING_PRIVATE_KEY",
        "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    ] {
        cmd.env_remove(name);
    }
    for property in [
        "java.library.path",
        "org.lwjgl.system.SharedLibraryExtractPath",
        "io.netty.native.workdir",
    ] {
        let mut arg = std::ffi::OsString::from(format!("-D{property}="));
        arg.push(&game.natives);
        cmd.arg(arg);
    }
    cmd.args(vm)
        .arg("-cp")
        .arg(&game.classpath)
        .arg(&game.main_class)
        .arg("--username")
        .arg(auth.nick.as_str())
        .arg("--uuid")
        .arg(auth.uuid.simple().to_string())
        .arg("--version")
        .arg(&game.version)
        .arg("--versionType")
        .arg("release")
        .arg("--gameDir")
        .arg(instance)
        .arg("--assetsDir")
        .arg(&game.assets)
        .arg("--assetIndex")
        .arg(&game.asset_index)
        .arg("--userType")
        .arg(if auth.access_token.is_some() {
            "msa"
        } else {
            "legacy"
        })
        .arg("--accessToken")
        .arg(auth.access_token.as_ref().map_or("0", |s| s.as_str()))
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd
}

pub(crate) async fn launch(app: AppHandle, paths: Paths, job: Job) -> Result<(), PublicError> {
    let game = app.state::<Game>();
    game.lock().crash = None;
    let data = &paths.data;
    let (prefs, heap_mib) = paths
        .run(|s| Ok((Preferences::load(s)?, memory::heap_mib(&s.settings)?)))
        .await?;
    let addr = config()
        .map_err(unavailable)?
        .server_address
        .ok_or_else(|| unavailable(()))?;
    let (vm, args) = options(&prefs, heap_mib, addr.as_str())?;
    job.stage(LaunchStage::Java)?;
    let (java, java_files) = runtime::ensure_java(data, &job).await?;
    job.stage(LaunchStage::Pack)?;
    {
        let _pack = sync::acquire()?;
        sync::install(data.clone(), &job).await?;
    }
    job.stage(LaunchStage::Minecraft)?;
    let installation = install::install(data, &job).await?;
    job.stage(LaunchStage::Launching)?;
    let auth = app.state::<Logins>().launch_auth(&paths).await?;
    let instance = Instance::open(data)?;
    servers::register(&instance.dir, addr.as_str())?;
    instance.initialize_options().map_err(unavailable)?;
    job.commit()?;
    let lease = app.state::<Registry>().lease(Some(&job))?;
    let failed = || {
        error(
            "launchFailed",
            "Não foi possível iniciar o processo do Minecraft.",
        )
    };
    let (send, stop) = oneshot::channel();
    let mut child = {
        let mut state = game.lock();
        let child = command(&java, &instance.dir, &installation, &auth, vm, args)
            .spawn()
            .map_err(|_| failed())?;
        let pid = child.id().ok_or_else(failed)?;
        *state = Process {
            pid: Some(pid),
            stop: Some(send),
            close: matches!(prefs.on_launch, OnLaunch::Close),
            crash: None,
        };
        child
    };
    drop(auth);
    if let Some(w) = app.get_webview_window("main") {
        match prefs.on_launch {
            OnLaunch::Stay => {}
            OnLaunch::Minimize => {
                let _ = w.minimize();
            }
            OnLaunch::Close => {
                let _ = w.hide();
            }
        }
    }
    tauri::async_runtime::spawn(async move {
        let crash = wait_for_exit(&mut child, stop)
            .await
            .filter(|status| !status.success())
            .map(|status| crash::diagnose(&instance.dir, status.code()));
        drop((java_files, installation, instance));
        let close = app.state::<Game>().finish(crash);
        drop(lease);
        if close {
            app.exit(0)
        } else if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    });
    Ok(())
}

#[test]
fn arguments_are_closed_and_quick_play_is_optional() -> Result<(), PublicError> {
    let mut p = Preferences {
        on_launch: OnLaunch::Stay,
        resolution: Resolution::Hd,
        quick_play: true,
        jvm_preset: Preset::CobblemonOptimized,
    };
    let (vm, args) = options(&p, 6 * 1024, "tucanomc.com.br")?;
    assert!(vm.contains(&"-Xmx6G".to_owned()));
    assert_eq!(
        args,
        [
            "--width",
            "1280",
            "--height",
            "720",
            "--quickPlayMultiplayer",
            "tucanomc.com.br"
        ]
    );
    for bad in [
        "a.com -jar x",
        "https://a.com",
        "-javaagent:evil",
        "a.com:0",
        "a.com\n",
    ] {
        assert!(options(&p, 6 * 1024, bad).is_err());
    }
    for preset in [Preset::Standard, Preset::CobblemonOptimized] {
        p.jvm_preset = preset;
        let vm = options(&p, 16_320, "a.com")?.0;
        assert!(vm.contains(&"-Xms1G".to_owned()));
        assert!(vm.contains(&"-Xmx16320M".to_owned()));
    }
    p.quick_play = false;
    assert_eq!(options(&p, 4 * 1024, "a.com")?.1.len(), 4);
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn game_stays_locked_until_child_exits() -> Result<(), Box<dyn std::error::Error>> {
    let jobs = Registry::default();
    let lease = jobs.lease(None).map_err(|_| "lease")?;
    let game = Game::default();
    let (send, stop) = oneshot::channel();
    let mut child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Milliseconds 250",
        ])
        .creation_flags(0x08000000)
        .spawn()?;
    *game.lock() = Process {
        pid: child.id(),
        stop: Some(send),
        ..Process::default()
    };
    assert_eq!(game.status().state, "running");
    assert!(child.try_wait()?.is_none());
    assert!(jobs.reserve(|_| {}).is_err());
    assert!(wait_for_exit(&mut child, stop)
        .await
        .is_some_and(|s| s.success()));
    assert!(child.try_wait()?.is_some());
    game.finish(None);
    drop(lease);
    assert_eq!(game.status().state, "idle");
    assert!(jobs.reserve(|_| {}).is_ok());
    Ok(())
}
