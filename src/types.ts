// 串口基础信息来自 Rust 后端 serial_list_ports 命令，前端只负责展示和选择。
export type SerialPortInfo = {
  portnum: string;
  portproduct: string;
};

// 这几个联合类型相当于“只能从固定值中选择”的枚举，能减少拼写错误。
// TCP/UDP 已在本阶段接入，与串口会话共用同一套会话架构。
export type ConnectionType = 'serial' | 'tcp_client' | 'tcp_server' | 'udp';
export type ConnectionStatus = 'closed' | 'connected';
// 内置视图键；插件注册的视图为任意字符串（plugin-<id>-<view>），运行时经注册表解析
export type BuiltinViewMode = 'detail' | 'split' | 'global' | 'forward';
export type ViewMode = BuiltinViewMode | (string & {});
export type ThemeMode = 'light' | 'dark' | 'system';
export type AppliedTheme = 'light' | 'dark';
// RX/TX 为数据方向；系统提示类信息不再作为消息方向存在（走中央 toast 通知）
export type MessageDirection = 'RX' | 'TX';

// 串口连接参数单独抽出来，方便以后做“场景保存”时直接序列化成配置文件。
export type SerialConfig = {
  port: string;
  baudRate: number;
  dataBits: number;
  parityBits: string;
  stopBits: number;
};

// 网络连接参数：TCP 客户端/UDP 用 host+port 作目标，TCP 服务端用 host+port 作监听地址
// （host 留空 = 后端绑定 0.0.0.0）；UDP 另有 localPort（本地绑定端口）与 localHost。
// 注意：localPort=0 时后端沿用目标 port（历史“对讲机式”行为，刻意保留，不是自动分配）。
export type NetConfig = {
  host: string;
  port: number;
  localPort: number;
  localHost: string;
};

// 会话内的一条收发记录：流式渲染的最小单元，time 只在需要时展示。
// raw 为原始字节（十六进制显示模式用；发送侧为实际写出的 UTF-8 字节）
// hexText / logSeg 是入库时一次性算好的派生文本：渲染层直接读，
// 避免每帧对 2000 行重算 HEX 与等级切片（v-memo 在“满 2000 条裁剪”稳态下会逐帧失效）。
// 唯一的例外：设备不发换行时，半行兜底入库的那条消息会随数据继续到达而就地补齐（见 version）。
export type SessionMessage = {
  id: string;
  time: string;
  direction: MessageDirection;
  text: string;
  raw?: number[];
  hexText?: string;
  logSeg?: Array<{ text: string; cls?: string }> | null;
  // 入队时刻的显示开关快照：方向前缀/HEX 只影响"新到的数据"，
  // 旧消息按入队时的规则渲染——切开关不全量翻转历史（大数据量切 HEX 不卡顿）。
  // 时间戳与方向字符的"显隐"由工具带「标签」总开关统一控制（纯显示层，立即生效）。
  snap?: { rx: boolean; tx: boolean; hex: boolean };
  // 入队时刻该方向显示开关处于关闭 → 整行隐藏（不补显示：重开只显示新数据）
  hidden?: boolean;
  // 内容版本号：仅"半行兜底后数据继续到达"时递增（同一条消息就地补齐）。
  // 消息对象是 markRaw 的，渲染层靠它得知该行需要重渲染并重测行高。
  version?: number;
};

// 一个 ConnectionSession 就是一条独立连接，也就是界面左侧列表中的一项。
// 关键点：每个会话自己保存 sendText/messages/status，所以多个连接互不影响。
export type ConnectionSession = {
  id: string;
  name: string;
  type: ConnectionType;
  status: ConnectionStatus;
  config: SerialConfig;
  net?: NetConfig;
  sendText: string;
  messages: SessionMessage[];
  messageCount: number;
  // 会话累计收发字节数：连接期间持续累加（重开连接不清零；点"清空"会一并归零，见 clearSessionReceive）
  txBytes: number;
  rxBytes: number;
  statusMsg: string;
  // 是否已加入总览：只有加入的会话，收发记录才会汇入总线时间线（选择性加入）
  inBus?: boolean;
  // 是否已提示过“消息达上限被裁剪”，避免重复刷屏
  warnedOverflow?: boolean;
  // 收发显示/跟随开关：每个会话独立，不再由全局工具带统一控制
  filterRx?: boolean;
  filterTx?: boolean;
  // 新消息到达时是否自动滚到底部（每个会话独立）
  autoScroll?: boolean;
  // 十六进制显示模式：亮起后收发数据以 HEX 字节流显示（默认字符串）
  hexMode?: boolean;
  // 发送框十六进制模式：输入内容按 HEX 解析后以原始字节发送（默认字符串模式）
  sendHexMode?: boolean;
};

// 全局消息总线用于把所有连接的收发记录放到同一个时间线里。
// 它不是替代每个会话的 messages，而是额外提供“跨连接观察顺序”的视角。
export type GlobalMessage = {
  id: string;
  time: string;
  sessionId: string;
  sessionName: string;
  direction: MessageDirection;
  text: string;
};

// 发送相关的可折叠选项：换行符 / 循环发送。
export type SendSettings = {
  newline: 'none' | 'lf' | 'crlf' | 'cr';
  loopSend: boolean;
  loopInterval: number;
};

// 快捷命令按钮：名称 + 内容，点击即发送。
export type QuickCommand = {
  name: string;
  text: string;
};

// 转发规则：来源会话收到的数据原样发往目标会话（仅限连接列表中已有的会话）
export type ForwardRule = {
  id: string;
  fromId: string;
  toId: string;
};
