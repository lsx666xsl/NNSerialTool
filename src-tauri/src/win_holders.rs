/*
 *   描述：串口占用者排查（Windows）。
 *         本项目串口是独占打开的（serialport 的 Windows 后端 CreateFileW share_mode = 0），
 *         第二个打开者只会拿到 "拒绝访问 (os error 5)"，看不出被谁占着。这里在打开失败时
 *         扫一遍系统句柄表，找出真正持有该 COM 设备对象的进程，把报错从"拒绝访问"
 *         变成"被 NNSerialTool.exe (PID 4512) 占用，请先在那里断开连接"。
 *
 *   设计要点：
 *   - 只在打开失败时调用（正常路径零开销）；扫描有 2s 预算，超时按"未识别"返回
 *   - 只依赖 windows-sys 的 FFI：GUI 用 `mod win_holders;`，nn 用 `#[path]` 引入同一份源码，
 *     nn 不会因此拖入 Tauri 依赖
 *   - 任何一步失败（句柄表取不到、进程打不开、对象名查不到）都退化为"未识别"，
 *     绝不 panic、绝不影响"打开失败"这条主流程
 *   - 逐级过滤后再查对象名：File 对象类型索引 → GetFileType(字符设备) → GetCommState，
 *     只有真串口句柄才会走 NtQueryObject，既快又避开命名管道等同步对象卡死的坑
 *   - 非 Windows 平台编译成空实现，调用方无需 cfg
 */

/*
*   描述：占用者（进程号 + 可执行文件名）
*/
// 非 Windows 平台不产生占用者，允许这两个类型在该平台"只定义不使用"
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortHolder {
    pub pid: u32,
    pub name: String,
}

/*
*   描述：打开失败的诊断结果
*/
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortDiagnosis {
    // 设备不存在：未插入 / 设备被禁用 / 重新枚举后 COM 号变了
    DeviceMissing,
    // 设备存在，找到了持有句柄的进程
    Occupied(Vec<PortHolder>),
    // 设备存在，但没识别出持有者（持有者是管理员权限进程、系统进程或驱动占用）
    Unidentified,
    // 平台不支持或扫描整体失败
    Unavailable,
}

/*
*   描述：排查某个串口当前被谁占用
*   说明：port 为 Win32 端口名（COM3）；非 Windows 平台恒为 Unavailable
*/
pub fn diagnose(port: &str) -> PortDiagnosis {
    #[cfg(windows)]
    {
        imp::diagnose(port)
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        PortDiagnosis::Unavailable
    }
}

/*
*   描述：把占用者列表排成一句话：`NNSerialTool.exe (PID 4512)、nn.exe (PID 7788)`
*   说明：超过 3 个只列前 3 个（串口独占，正常只有一个，多出来的通常是重复打开同一设备的残留句柄）
*/
pub fn describe_holders(holders: &[PortHolder]) -> String {
    const SHOW: usize = 3;
    let mut text = holders
        .iter()
        .take(SHOW)
        .map(|h| format!("{} (PID {})", h.name, h.pid))
        .collect::<Vec<_>>()
        .join("、");
    if holders.len() > SHOW {
        text.push_str(&format!(" 等 {} 个进程", holders.len()));
    }
    text
}

/*
*   描述：打开失败时给用户看的完整说明（GUI 与 nn 共用，保证两处口径一致）
*   传参：port：端口名；os_error：底层驱动返回的原始错误文本
*   返回：单行中文说明，可直接进状态栏 / stderr
*/
pub fn explain_open_failure(port: &str, os_error: &str) -> String {
    explain_open_failure_for(port, os_error, diagnose(port))
}

// 纯文案分支：诊断结果已定，只负责拼句子（便于单测覆盖每个分支）
fn explain_open_failure_for(port: &str, os_error: &str, diagnosis: PortDiagnosis) -> String {
    match diagnosis {
        PortDiagnosis::DeviceMissing => format!(
            "打开 {} 失败：设备不存在或已断开（{}），请检查 USB 线与 COM 号",
            port, os_error
        ),
        PortDiagnosis::Occupied(list) => format!(
            "打开 {} 失败：已被 {} 占用，请先在该程序里断开连接后重试",
            port,
            describe_holders(&list)
        ),
        PortDiagnosis::Unidentified => format!(
            "打开 {} 失败：{}；端口被其他程序占用，但没能识别出占用进程（对方可能以管理员权限运行）",
            port, os_error
        ),
        PortDiagnosis::Unavailable => format!(
            "打开 {} 失败：{}（端口可能正被其他程序占用）",
            port, os_error
        ),
    }
}

// ============ Windows 实现 ============
#[cfg(windows)]
mod imp {
    use super::{PortDiagnosis, PortHolder};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::os::windows::io::AsRawHandle;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Devices::Communication::{GetCommState, DCB};
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, HANDLE, DUPLICATE_SAME_ACCESS,
    };
    use windows_sys::Win32::Storage::FileSystem::{GetFileType, QueryDosDeviceW, FILE_TYPE_CHAR};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Wdk::Foundation::NtQueryObject;
    use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;

    // OBJECT_INFORMATION_CLASS::ObjectNameInformation（windows-sys 未导出该常量）
    const OBJECT_NAME_INFORMATION_CLASS: i32 = 1;
    // SYSTEM_INFORMATION_CLASS::SystemExtendedHandleInformation（同上）
    const SYSTEM_EXTENDED_HANDLE_INFORMATION: i32 = 64;
    // STATUS_INFO_LENGTH_MISMATCH：缓冲区不够，按返回的长度重来
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
    // 扫描预算：超时按"未识别"收工，避免个别句柄查询卡死 UI / CLI
    const SCAN_BUDGET: Duration = Duration::from_millis(2000);
    // 句柄表缓冲上限（64MB）：异常环境下的兜底，正常约 1~4MB
    const MAX_BUFFER: usize = 64 << 20;
    // 单飞闸门：同一时刻只允许一次扫描（被卡住的那次结束前不再起新线程）
    static SCANNING: AtomicBool = AtomicBool::new(false);

    #[repr(C)]
    struct SystemHandleInfoEx {
        number_of_handles: usize,
        reserved: usize,
    }

    #[repr(C)]
    struct SystemHandleEntryEx {
        object: *mut c_void,
        unique_process_id: usize,
        handle_value: usize,
        granted_access: u32,
        creator_back_trace_index: u16,
        object_type_index: u16,
        handle_attributes: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[repr(C)]
    struct ObjectNameInformation {
        name: UnicodeString,
    }

    pub(super) fn diagnose(port: &str) -> PortDiagnosis {
        // ① 设备不存在就没有"占用者"可谈，先按 DOS 设备名判存在性
        let Some(device) = device_path(port) else {
            return PortDiagnosis::DeviceMissing;
        };
        // ② 扫句柄表找持有者（带超时：个别句柄可能长时间不返回）
        let (holders, truncated) = scan_with_budget(&device);
        if !holders.is_empty() {
            return PortDiagnosis::Occupied(holders);
        }
        if truncated {
            return PortDiagnosis::Unavailable;
        }
        PortDiagnosis::Unidentified
    }

    /*
    *   描述：把 DOS 设备名（COM3 / C:）解析成内核对象路径（\Device\Serial0）
    *   说明：QueryDosDeviceW 可能返回多个以 \0 分隔的目标，取第一个即可
    */
    pub(super) fn device_path(name: &str) -> Option<String> {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut buf = [0u16; 512];
        let n = unsafe { QueryDosDeviceW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        if n == 0 {
            return None;
        }
        let len = n as usize;
        let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
        if end == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    /*
    *   描述：扫描系统句柄表，找出持有 device 的进程
    *   说明：扫描会 DuplicateHandle + GetCommState 触碰别的进程的句柄，
    *         极少数句柄（驱动异常/设备半死）上这些调用可能长时间不返回，
    *         所以真实扫描放在独立线程里跑，超时立即返回，并把线程留给它自己收尾。
    *         同时用 SCANNING 做单飞：卡住的那次没结束前不再起新线程，避免堆积。
    *   返回：(占用者列表, 是否超时/不可用)
    */
    pub(super) fn scan_with_budget(device: &str) -> (Vec<PortHolder>, bool) {
        if SCANNING.swap(true, Ordering::SeqCst) {
            return (Vec::new(), true);
        }
        let (tx, rx) = mpsc::channel();
        let target = device.to_string();
        std::thread::spawn(move || {
            let result = scan(&target);
            let _ = tx.send(result);
            // 无论结果是否被接收（超时后接收端已走），都要放开单飞闸门
            SCANNING.store(false, Ordering::SeqCst);
        });
        match rx.recv_timeout(SCAN_BUDGET) {
            Ok(result) => result,
            Err(_) => (Vec::new(), true),
        }
    }

    /*
    *   描述：真正的扫描（只在 scan_with_budget 拉起的线程里执行）
    *   返回：(占用者列表, 是否因预算超时提前收工)
    */
    fn scan(device: &str) -> (Vec<PortHolder>, bool) {
        let self_pid = unsafe { GetCurrentProcessId() };
        // 用于确定"File"对象的类型索引：先开一个自己的文件句柄，快照里按 pid+handle 反查
        let probe = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::File::open(p).ok());
        let Some(buf) = query_handles() else {
            return (Vec::new(), true);
        };
        let file_type = probe
            .as_ref()
            .and_then(|f| type_index_of(&buf, self_pid, f.as_raw_handle() as usize));
        let info = unsafe { &*(buf.as_ptr() as *const SystemHandleInfoEx) };
        let entry_size = size_of::<SystemHandleEntryEx>();
        let offset = size_of::<SystemHandleInfoEx>();
        // 边界兜底：头部计数不可信时按缓冲实际容量裁剪，绝不越界读
        let max_entries = buf.len().saturating_mul(8).saturating_sub(offset) / entry_size;
        let count = info.number_of_handles.min(max_entries);

        let mut holders: Vec<PortHolder> = Vec::new();
        let mut seen: Vec<u32> = Vec::new();
        let mut procs: HashMap<u32, Option<HANDLE>> = HashMap::new();
        let started = Instant::now();
        let mut truncated = false;

        for i in 0..count {
            if started.elapsed() > SCAN_BUDGET {
                truncated = true;
                break;
            }
            let entry = unsafe {
                &*((buf.as_ptr() as *const u8)
                    .add(offset + i * entry_size) as *const SystemHandleEntryEx)
            };
            let pid = entry.unique_process_id as u32;
            // 跳过：系统空闲进程、自己（自己占用会走"已在本应用打开"分支）、无效访问权限
            if pid == 0 || pid == self_pid || entry.granted_access == 0 {
                continue;
            }
            // 串口句柄是 File 对象；类型索引对不上直接跳过，省掉后面的驱动调用
            if let Some(t) = file_type {
                if entry.object_type_index != t {
                    continue;
                }
            }
            if seen.contains(&pid) {
                continue;
            }
            let proc = *procs.entry(pid).or_insert_with(|| open_process(pid));
            let Some(proc) = proc else {
                continue;
            };
            if !holds_device(proc, entry.handle_value, device) {
                continue;
            }
            seen.push(pid);
            holders.push(PortHolder {
                pid,
                name: process_name(proc).unwrap_or_else(|| "未知进程".to_string()),
            });
        }

        for handle in procs.values().flatten() {
            unsafe { CloseHandle(*handle) };
        }
        holders.sort_by_key(|h| h.pid);
        (holders, truncated)
    }

    /*
    *   描述：pid 的某个句柄是否指向 device（可执行体）
    *   说明：DuplicateHandle 复制一份到本进程后逐级过滤：
    *         先 GetFileType 判字符设备，再 GetCommState 判串口，
    *         最后查对象名与 QueryDosDevice 的目标比对——全部命中才算
    */
    fn holds_device(proc: HANDLE, handle_value: usize, device: &str) -> bool {
        let mut dup: HANDLE = ptr::null_mut();
        let dup_ok = unsafe {
            DuplicateHandle(
                proc,
                handle_value as HANDLE,
                GetCurrentProcess(),
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        } != 0;
        if !dup_ok {
            return false;
        }
        // 串口是字符设备：GetFileType 只查句柄类型（不走驱动 IRP，微秒级），
        // 先用它把普通文件/管道滤掉，只有字符设备才值得付 GetCommState 的驱动调用开销
        // （每个驱动调用约 1ms，若不滤掉，几万个文件句柄会让整轮扫描远超预算）
        if unsafe { GetFileType(dup) } != FILE_TYPE_CHAR {
            unsafe { CloseHandle(dup) };
            return false;
        }
        let matched = is_comm_handle(dup) && object_name(dup).is_some_and(|n| same_device(&n, device));
        unsafe { CloseHandle(dup) };
        matched
    }

    // 句柄是不是通信设备（非串口句柄直接失败；真串口上是一次驱动调用，约 1ms）
    fn is_comm_handle(handle: HANDLE) -> bool {
        let mut dcb: DCB = unsafe { zeroed() };
        dcb.DCBlength = size_of::<DCB>() as u32;
        let ok = unsafe { GetCommState(handle, &mut dcb) };
        ok != 0
    }

    /*
    *   描述：查询句柄指向的内核对象名（\Device\Serial0）
    *   说明：只对已确认是串口句柄的句柄调用，规避命名管道等同步对象上 NtQueryObject 卡死的坑
    */
    fn object_name(handle: HANDLE) -> Option<String> {
        // 1KB 足够：返回结构（16B）+ 对象名（UNICODE_STRING 指向同一块缓冲）
        let mut buf: Vec<u64> = vec![0; 128];
        let mut ret: u32 = 0;
        let status = unsafe {
            NtQueryObject(
                handle,
                OBJECT_NAME_INFORMATION_CLASS,
                buf.as_mut_ptr() as *mut c_void,
                (buf.len() * size_of::<u64>()) as u32,
                &mut ret,
            )
        };
        if status < 0 {
            return None;
        }
        let info = unsafe { &*(buf.as_ptr() as *const ObjectNameInformation) };
        let len = (info.name.length / 2) as usize;
        if len == 0 || info.name.buffer.is_null() {
            return None;
        }
        let wide = unsafe { std::slice::from_raw_parts(info.name.buffer, len) };
        Some(String::from_utf16_lossy(wide))
    }

    // 对象名与 QueryDosDevice 的目标是否同一设备（大小写不敏感，允许带子路径）
    fn same_device(name: &str, device: &str) -> bool {
        if name.eq_ignore_ascii_case(device) {
            return true;
        }
        let prefix = format!("{}\\", device);
        name.len() > prefix.len()
            && name.is_char_boundary(prefix.len())
            && name[..prefix.len()].eq_ignore_ascii_case(&prefix)
    }

    /*
    *   描述：拉一份系统句柄表快照
    *   说明：SystemExtendedHandleInformation 返回 64 位条目（pid/handle 都是 usize），
    *         缓冲不足时按返回长度翻倍重试，最多 8 轮
    */
    fn query_handles() -> Option<Vec<u64>> {
        let mut len = 1 << 20;
        for _ in 0..8 {
            let mut buf: Vec<u64> = vec![0; len / size_of::<u64>()];
            let mut ret: u32 = 0;
            let status = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_EXTENDED_HANDLE_INFORMATION,
                    buf.as_mut_ptr() as *mut c_void,
                    len as u32,
                    &mut ret,
                )
            };
            if status == 0 {
                return Some(buf);
            }
            if status != STATUS_INFO_LENGTH_MISMATCH {
                return None;
            }
            len = (ret as usize).max(len * 2);
            if len > MAX_BUFFER {
                return None;
            }
        }
        None
    }

    // 在快照里按 pid + 句柄值反查对象类型索引（用来识别"File"类型）
    fn type_index_of(buf: &[u64], pid: u32, handle_value: usize) -> Option<u16> {
        let info = unsafe { &*(buf.as_ptr() as *const SystemHandleInfoEx) };
        let entry_size = size_of::<SystemHandleEntryEx>();
        let offset = size_of::<SystemHandleInfoEx>();
        let max_entries = buf.len().saturating_mul(8).saturating_sub(offset) / entry_size;
        for i in 0..info.number_of_handles.min(max_entries) {
            let entry = unsafe {
                &*((buf.as_ptr() as *const u8).add(offset + i * entry_size)
                    as *const SystemHandleEntryEx)
            };
            if entry.unique_process_id as u32 == pid && entry.handle_value == handle_value {
                return Some(entry.object_type_index);
            }
        }
        None
    }

    fn open_process(pid: u32) -> Option<HANDLE> {
        let handle = unsafe {
            OpenProcess(
                PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if handle.is_null() {
            None
        } else {
            Some(handle)
        }
    }

    // 进程可执行文件名（只要文件名，不要全路径）
    fn process_name(proc: HANDLE) -> Option<String> {
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(proc, 0, buf.as_mut_ptr(), &mut size) };
        if ok == 0 || size == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        let name = path
            .rsplit(['\\', '/'])
            .next()
            .filter(|s| !s.is_empty())?
            .to_string();
        Some(name)
    }

    // ===== 测试用：本机某文件的设备路径（C:\x\y.tmp → \Device\HarddiskVolumeN\x\y.tmp） =====
    #[cfg(test)]
    pub(super) fn local_file_device_path(path: &std::path::Path) -> Option<String> {
        let text = path.to_string_lossy();
        if text.len() < 3 || !text.is_char_boundary(2) {
            return None;
        }
        let (drive, rest) = text.split_at(2);
        if !rest.starts_with(['\\', '/']) {
            return None;
        }
        let root = device_path(drive)?;
        Some(format!("{}{}", root, rest))
    }

    // ===== 测试用：列出 pid 所有 File 类型句柄的对象名（跨进程 DuplicateHandle 链路验证） =====
    #[cfg(test)]
    pub(super) fn file_handle_names(pid: u32) -> Vec<String> {
        let mut names = Vec::new();
        let Some(probe) = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::File::open(p).ok())
        else {
            return names;
        };
        let self_pid = unsafe { GetCurrentProcessId() };
        let Some(buf) = query_handles() else {
            return names;
        };
        let Some(file_type) = type_index_of(&buf, self_pid, probe.as_raw_handle() as usize) else {
            return names;
        };
        let info = unsafe { &*(buf.as_ptr() as *const SystemHandleInfoEx) };
        let entry_size = size_of::<SystemHandleEntryEx>();
        let offset = size_of::<SystemHandleInfoEx>();
        let max_entries = buf.len().saturating_mul(8).saturating_sub(offset) / entry_size;
        for i in 0..info.number_of_handles.min(max_entries) {
            let entry = unsafe {
                &*((buf.as_ptr() as *const u8).add(offset + i * entry_size)
                    as *const SystemHandleEntryEx)
            };
            if entry.unique_process_id as u32 != pid || entry.object_type_index != file_type {
                continue;
            }
            if let Some(name) = object_name_of_handle(pid, entry.handle_value) {
                names.push(name);
            }
        }
        names
    }

    // ===== 测试用：查"某进程某个句柄"的对象名，验证 DuplicateHandle + NtQueryObject 链路 =====
    #[cfg(test)]
    pub(super) fn object_name_of_handle(pid: u32, handle_value: usize) -> Option<String> {
        let proc = open_process(pid)?;
        let mut dup: HANDLE = ptr::null_mut();
        let ok = unsafe {
            DuplicateHandle(
                proc,
                handle_value as HANDLE,
                GetCurrentProcess(),
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        let result = if ok == 0 { None } else { object_name(dup) };
        if !dup.is_null() {
            unsafe { CloseHandle(dup) };
        }
        unsafe { CloseHandle(proc) };
        result
    }
}

// ============ 单元测试 ============
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_holders_limits_and_formats() {
        let one = vec![PortHolder {
            pid: 4512,
            name: "NNSerialTool.exe".into(),
        }];
        assert_eq!(describe_holders(&one), "NNSerialTool.exe (PID 4512)");
        assert_eq!(describe_holders(&[]), "");

        let many = (0..5)
            .map(|i| PortHolder {
                pid: i as u32,
                name: format!("p{}.exe", i),
            })
            .collect::<Vec<_>>();
        let text = describe_holders(&many);
        assert!(text.contains("p0.exe (PID 0)"));
        assert!(text.contains("p2.exe (PID 2)"));
        assert!(!text.contains("p3.exe"));
        assert!(text.ends_with("等 5 个进程"));
    }

    #[test]
    fn explain_open_failure_covers_occupied_branch() {
        // 纯文案分支：占用者已知时应点名进程与 PID，且不再重复底层错误文本
        let text = explain_open_failure_for(
            "COM3",
            "拒绝访问。",
            PortDiagnosis::Occupied(vec![PortHolder {
                pid: 7788,
                name: "nn.exe".into(),
            }]),
        );
        assert!(text.contains("n.exe (PID 7788)"), "实际: {}", text);
        assert!(text.contains("请先在该程序里断开连接后重试"));
    }

    #[cfg(windows)]
    #[test]
    fn missing_device_is_reported_as_device_missing() {
        // 不存在的端口名：QueryDosDevice 失败 → DeviceMissing，不做句柄扫描
        assert_eq!(diagnose("COM_NN_NO_SUCH_PORT"), PortDiagnosis::DeviceMissing);
        let text = explain_open_failure("COM_NN_NO_SUCH_PORT", "系统找不到指定的文件。");
        assert!(text.contains("设备不存在或已断开"));
        assert!(text.contains("COM_NN_NO_SUCH_PORT"));
    }

    #[cfg(windows)]
    #[test]
    fn device_path_resolves_system_drive() {
        let root = imp::device_path("C:");
        assert!(root.is_some(), "C: 应能解析成内核设备路径");
        assert!(root.unwrap().starts_with("\\Device\\"));
    }

    #[cfg(windows)]
    #[test]
    fn snapshot_finds_and_names_own_file_handle() {
        // 端到端验证：句柄表快照 → DuplicateHandle → NtQueryObject 对象名
        // 用自己进程里打开的临时文件做样本（不依赖任何硬件）
        let path = std::env::temp_dir().join(format!("nn-holder-{}.tmp", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let raw = {
            use std::os::windows::io::AsRawHandle;
            file.as_raw_handle() as usize
        };
        let expected = imp::local_file_device_path(&path);
        let actual = imp::object_name_of_handle(std::process::id(), raw);
        drop(file);
        std::fs::remove_file(&path).ok();

        let expected = expected.expect("应能构造出文件的设备路径");
        let actual = actual.expect("应能查出句柄的对象名");
        assert!(
            actual.eq_ignore_ascii_case(&expected),
            "对象名不匹配: actual={} expected={}",
            actual,
            expected
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "需要外部进程配合，手动跑：cargo test --bin nn -- --ignored"]
    fn cross_process_handle_name_is_resolved() {
        // 关键链路的真实验证：拿别的进程的句柄 → OpenProcess(PROCESS_DUP_HANDLE)
        // → DuplicateHandle → NtQueryObject 取对象名。若这一步不通，"谁占着端口"就永远查不到。
        let path = std::env::temp_dir().join(format!("nn-holder-x-{}.tmp", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        let mut child = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "$f=[System.IO.File]::Open('{}','Open','ReadWrite','None'); Start-Sleep -Seconds 20",
                    path.display()
                ),
            ])
            .spawn()
            .expect("启动辅助进程失败");
        let pid = child.id();

        let mut found = false;
        let mut last_seen = 0usize;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let names = imp::file_handle_names(pid);
            last_seen = last_seen.max(names.len());
            if names.iter().any(|n| n.to_lowercase().contains("nn-holder-x-")) {
                found = true;
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        std::fs::remove_file(&path).ok();
        assert!(
            found,
            "未能在子进程里找到该文件的句柄对象名（最多解析到 {} 个 File 句柄名）",
            last_seen
        );
    }

    #[cfg(windows)]
    #[test]
    fn scan_returns_no_holder_for_unused_device() {
        // 没人持有的设备路径：扫描应在预算内返回空，不 panic、不卡死调用方
        let started = std::time::Instant::now();
        let (holders, truncated) = imp::scan_with_budget("\\Device\\NNNoSuchSerialDevice");
        let elapsed = started.elapsed();
        assert!(holders.is_empty(), "不应找到占用者: {:?}", holders);
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "扫描耗时异常: {:?}（truncated={}）",
            elapsed,
            truncated
        );
    }
}
