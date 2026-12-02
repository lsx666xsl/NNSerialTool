// ============ 模块声明 ============
use tauri::Manager;

mod files;
mod fonts;
mod net;
mod serial;
mod win_holders; // 串口占用者排查（Windows 句柄扫描；nn 通过 #[path] 共用同一份源码）

use files::*;
use fonts::*;
use net::*;
use serial::*;

/*
*   描述：当前 epoch 毫秒。数据收发事件用它带上“到达时间”，
*         前端据此显示时间戳——不受合帧/后台节流导致的显示延迟影响。
*/
pub(crate) fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ============ Tauri 应用入口 ============
// #[cfg_attr(mobile, ...)] 是条件编译：
//   - 桌面端（Windows/macOS/Linux）：这行不起作用，run 就是普通函数
//   - 移动端（iOS/Android）：给 run 函数加上 mobile_entry_point 属性
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default() // 创建 Tauri 应用构建器
        .plugin(tauri_plugin_opener::init()) // 注册 opener 插件（打开 URL/文件）
        .plugin(tauri_plugin_dialog::init()) // 注册 dialog 插件（原生目录选择器）
        .plugin(tauri_plugin_updater::Builder::new().build()) // 原地更新（签名校验 + 静默安装）
        .plugin(tauri_plugin_process::init()) // 更新安装后自动重启
        .manage(SharedState::default()) // 将串口状态注入为全局共享状态
        .manage(SharedNetState::default()) // 将网络连接状态注入为全局共享状态
        .invoke_handler(tauri::generate_handler![
            // 注册所有命令（前端才能 invoke 调用）
            serial_list_ports, // 列出可用串口
            serial_baudrate_list,
            serial_databit_list,
            serial_paritybit_list,
            serial_stopbit_list,
            serial_open,
            serial_close,
            serial_close_all, // 关闭全部串口（前端初始化时清理残留句柄）
            serial_write,
            serial_log_write,
            serial_log_dir,    // 默认日志导出目录（应用日志目录，失败回退 exe/log）
            system_fonts_list, // 枚举 Windows 已安装字体（设置字体下拉）
            serial_auto_send_start,
            serial_auto_send_stop,
            serial_set_baudrate,
            net_open, // 打开网络连接（TCP 客户端/服务端/UDP）
            net_close,
            net_close_all, // 关闭全部网络连接（前端初始化时清理残留监听）
            net_write,
            net_auto_send_start,
            net_auto_send_stop,
            net_local_ips,
            // 插件文件桥（WebView 无磁盘权限，插件安装/读取/卸载与固件导出走这里）
            plugin_install, // 事务安装插件（staging + rename，失败不留半成品）
            plugin_read_text,
            plugin_list_ids,
            plugin_remove_dir,
            import_plugin_zip, // 原生对话框选择本地插件包（zip）并读取字节
            export_text_files, // 原生目录选择 + 多文本文件覆盖写（固件协议文件导出）
        ])
        .setup(|app| {
            // 任务栏/标题栏图标偶发变白（窗口重建后图标丢失）的缓解：
            // 启动时显式重设主窗口图标（取应用默认图标）
            if let Some(win) = app.get_webview_window("main") {
                if let Some(icon) = app.default_window_icon().cloned() {
                    let _ = win.set_icon(icon);
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // 应用退出（窗口关闭/进程结束）：强制释放全部串口句柄与网络监听，
            // 避免退出后端口仍被占用（下次启动报 os error 10048 / 串口打不开）
            if let tauri::RunEvent::Exit = event {
                serial::close_all_sync(app_handle.state::<SharedState>().inner());
                net::close_all_sync(app_handle.state::<SharedNetState>().inner());
            }
        });
}
