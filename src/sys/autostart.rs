use std::env;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, VARIANT_BOOL};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ILogonTrigger, ITaskService, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUNLEVEL_HIGHEST, TASK_TRIGGER_LOGON, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface, PCWSTR, w};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const REG_VALUE_NAME: PCWSTR = w!("Sniptak");
const TASK_NAME: &str = "SniptakAutoStart";

/// Tolerant COM STA init (ignores S_FALSE and RPC_E_CHANGED_MODE).
pub fn ensure_com_sta() {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() && hr != S_FALSE && hr != RPC_E_CHANGED_MODE {
            // Best-effort; COM may already be initialized in another mode on this thread.
        }
    }
}

/// Query real OS autostart status: `(enabled, admin_mode)`.
pub fn query_autostart_state() -> (bool, bool) {
    if is_scheduled_task_present() {
        return (true, true);
    }
    if is_registry_run_present() {
        return (true, false);
    }
    (false, false)
}

/// Apply desired autostart mode to Registry / Task Scheduler.
pub fn apply_autostart(enabled: bool, admin_mode: bool) -> Result<(), String> {
    if !enabled {
        let _ = remove_registry_run();
        let _ = remove_scheduled_task();
        return Ok(());
    }

    let exe_path = env::current_exe().map_err(|e| format!("无法获取程序路径: {e}"))?;
    let exe_str = exe_path.to_string_lossy().into_owned();

    if admin_mode {
        create_scheduled_task(&exe_str)?;
        let _ = remove_registry_run();
        Ok(())
    } else {
        let _ = remove_scheduled_task();
        set_registry_run(&exe_str)
    }
}

fn is_registry_run_present() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut size: u32 = 0;
        let ok = RegQueryValueExW(hkey, REG_VALUE_NAME, None, None, None, Some(&mut size)).is_ok();
        let _ = RegCloseKey(hkey);
        ok && size > 0
    }
}

fn set_registry_run(exe_path: &str) -> Result<(), String> {
    let quoted = format!("\"{exe_path}\"");
    let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe {
        std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * std::mem::size_of::<u16>())
    };
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_WRITE, &mut hkey)
            .ok()
            .map_err(|e| crate::format_win_err("打开注册表失败", e))?;
        let res = RegSetValueExW(hkey, REG_VALUE_NAME, Some(0), REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        res.ok().map_err(|e| crate::format_win_err("写入开机自启注册表失败", e))
    }
}

fn remove_registry_run() -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, Some(0), KEY_WRITE, &mut hkey).is_err() {
            return Ok(());
        }
        let _ = RegDeleteValueW(hkey, REG_VALUE_NAME);
        let _ = RegCloseKey(hkey);
        Ok(())
    }
}

fn connect_task_service() -> Result<ITaskService, String> {
    ensure_com_sta();
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| crate::format_win_err("初始化任务计划服务失败", e))?;
        service
            .Connect(
                &VARIANT::default(),
                &VARIANT::default(),
                &VARIANT::default(),
                &VARIANT::default(),
            )
            .map_err(|e| crate::format_win_err("连接任务计划服务失败", e))?;
        Ok(service)
    }
}

fn is_scheduled_task_present() -> bool {
    let Ok(service) = connect_task_service() else {
        return false;
    };
    unsafe {
        let Ok(folder) = service.GetFolder(&BSTR::from("\\")) else {
            return false;
        };
        folder.GetTask(&BSTR::from(TASK_NAME)).is_ok()
    }
}

fn create_scheduled_task(exe_path: &str) -> Result<(), String> {
    let service = connect_task_service()?;
    unsafe {
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| crate::format_win_err("获取任务计划根目录失败", e))?;
        let task = service
            .NewTask(0)
            .map_err(|e| crate::format_win_err("创建任务定义失败", e))?;

        if let Ok(reg_info) = task.RegistrationInfo() {
            let _ = reg_info.SetDescription(&BSTR::from("Sniptak 管理员提权开机自启"));
        }

        if let Ok(principal) = task.Principal() {
            let _ = principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN);
            let _ = principal.SetRunLevel(TASK_RUNLEVEL_HIGHEST);
        }

        if let Ok(settings) = task.Settings() {
            let _ = settings.SetDisallowStartIfOnBatteries(VARIANT_BOOL(0));
            let _ = settings.SetStopIfGoingOnBatteries(VARIANT_BOOL(0));
            let _ = settings.SetExecutionTimeLimit(&BSTR::from("PT0S"));
        }

        let triggers = task
            .Triggers()
            .map_err(|e| crate::format_win_err("获取触发器集合失败", e))?;
        let trigger = triggers
            .Create(TASK_TRIGGER_LOGON)
            .map_err(|e| crate::format_win_err("创建登录触发器失败", e))?;
        if let Ok(logon) = trigger.cast::<ILogonTrigger>() {
            let _ = logon.SetId(&BSTR::from("LogonTrigger1"));
        }

        let actions = task
            .Actions()
            .map_err(|e| crate::format_win_err("获取动作集合失败", e))?;
        let action = actions
            .Create(TASK_ACTION_EXEC)
            .map_err(|e| crate::format_win_err("创建执行动作失败", e))?;
        let exec: IExecAction = action
            .cast()
            .map_err(|e| crate::format_win_err("转换执行动作接口失败", e))?;
        exec.SetPath(&BSTR::from(exe_path))
            .map_err(|e| crate::format_win_err("设置执行路径失败", e))?;

        folder
            .RegisterTaskDefinition(
                &BSTR::from(TASK_NAME),
                &task,
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::default(),
                &VARIANT::default(),
                TASK_LOGON_INTERACTIVE_TOKEN,
                &VARIANT::default(),
            )
            .map_err(|e| crate::format_win_err("注册管理员自启任务失败（请以管理员身份运行一次后再勾选）", e))?;
        Ok(())
    }
}

fn remove_scheduled_task() -> Result<(), String> {
    let service = connect_task_service()?;
    unsafe {
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| crate::format_win_err("获取任务计划根目录失败", e))?;
        let _ = folder.DeleteTask(&BSTR::from(TASK_NAME), 0);
        Ok(())
    }
}
