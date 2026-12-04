<script setup lang="ts">
import { computed, nextTick, onActivated, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue';
import type { SessionMessage } from '../types';
import { fontSize, patchedMessages, showMessageMeta } from '../stores/appStore';
import MessageChunk from './MessageChunk.vue';

// 流式消息区：详情视图与分屏视图共用。
// 时间戳与 RX/TX 是"前缀标签"，仅作显示；工具栏的「标签」总开关可一次性隐藏全部标签
//（不影响接收、方向过滤与消息内容）。自动滚动是每个会话自己的开关（由父组件传入），
// 勾选后只要有新消息就滚到最底下；“↓ 最新”按钮仅在「内容溢出出现滚动条 且 不在底部」时动态出现。
// 支持 Ctrl+滚轮实时调整字号（11-22）。
const props = defineProps<{
  // 所属会话 id：用于过滤 store 的补齐事件流（patchedMessages 是全局的，多实例共用）
  sessionId: string;
  messages: SessionMessage[];
  autoScroll: boolean;
}>();

// 点「↓ 最新」= 用户表达“回到最新并继续跟随”，由父组件把该会话的自动滚动重新打开
const emit = defineEmits<{ (e: 'follow'): void }>();

// 方向过滤（入队时打标，不补显示）：RX/TX 关闭期间收到的行整行隐藏（数据照常接收与计数，
// 只是永不入框）；重开只显示之后的新数据。
// 维护方式：不每帧对整表 filter（10 万行时那是 O(n) 的固定开销），
// 而是增量追加；结构变化（清空/裁剪/换会话）才整体重建。
// 用 shallowRef 保存数组本身：赋值即触发依赖，避免“改了普通数组但视图不知道”的隐蔽失同步。
const visibleRows = shallowRef<SessionMessage[]>([]);
let syncedCount = 0;
let syncedHead = '';
let lastMessageArray: SessionMessage[] | undefined;
// 当前正在跟住的"增长行"（见 stickToRow）：声明在这里是因为 syncVisible 要在切换会话时清它，
// 而 syncVisible 的 immediate 首跑发生在 setup 同步阶段，晚于这里声明会触发 TDZ。
// stickingRowAt：最后一次补齐该行的时刻——超过 500ms 没补齐视为"已停止增长"，新行来了就贴底。
let stickingRow: SessionMessage | undefined;
let stickingRowAt = 0;
// 可见行数组的内容版本号：原地追加后靠它触发窗口重算（可见数组本身不再是“每帧新对象”）
const rowsVersion = ref(0);

const syncVisible = () => {
  const all = props.messages;
  // 数组身份变化 = 切换会话（即使新旧消息数相同也必须重建），不能只比较 length
  if (all !== lastMessageArray) {
    lastMessageArray = all;
    syncedCount = 0;
    syncedHead = '';
    visibleRows.value = [];
    rowsVersion.value++;
    stickingRow = undefined; // 切换会话：上一会话的增长行不再有效
  }
  const rebuilt = all.length < syncedCount || (syncedCount > 0 && all[0]?.id !== syncedHead);
  if (rebuilt) {
    // 裁剪最早的行（或切换会话）要整表重建：先记住正在看的那一行，重建后贴回原处，
    // 否则 10 万行级别的裁剪会让视野一次跳走两万行（实测 scrollTop -820,000px）。
    const anchor = captureViewAnchor();
    const oldVisible = visibleRows.value;
    const next: SessionMessage[] = [];
    for (let i = 0; i < all.length; i++) if (!all[i].hidden) next.push(all[i]);
    syncedCount = all.length;
    syncedHead = all[0]?.id ?? '';
    visibleRows.value = next;
    rowsVersion.value++;
    if (anchor) {
      const oldIdx = indexOfId(oldVisible, anchor.id);
      const newIdx = indexOfId(next, anchor.id);
      if (oldIdx > 0 && newIdx >= 0) compensateRemovedRows(oldIdx - newIdx); // 旧索引仍在：先拉回锚点行
      void nextTick(() => restoreViewAnchor(anchor)); // DOM 更新后按实测像素精修
    }
    return;
  }
  if (all.length === syncedCount) {
    // 长度没变但内容可能被整体替换（例如清空后又立刻收到同样条数）：靠上面的身份检查兜底
    return;
  }
  // 追加：**原地 push + 版本号**，不再整数组 slice() 复制。
  // 之前每帧复制整条可见数组（10 万行时每帧复制 10 万引用）→ 数组身份每帧都变，
  // 窗口整体重渲染 + GC 抖动，视觉上就是“闪”。
  const cur = visibleRows.value;
  for (let i = syncedCount; i < all.length; i++) if (!all[i].hidden) cur.push(all[i]);
  syncedCount = all.length;
  rowsVersion.value++;
};

// 就地增长的行（半行兜底后数据继续到达）：消息对象是 markRaw 的，数组长度不变、
// 模板读它的字段也不建立响应式依赖，上面的 length watch 不会触发。
// 由 store 的 patchedMessages 事件流驱动（patchMessageText 只追加）：本实例按游标消费新增部分，
// 把这些行的实测高度退回重测，并重算窗口切片让 v-memo 按 [id, version] 只放行被补齐的那一行。
// 只读不写：单屏 + 分屏多个 MessageFlow 实例各自维护游标，互不干扰，也没有"watch 里改源"的递归。
let patchCursor = 0;
watch(patchedMessages, (stream) => {
  // 事件流被 store 裁短（静默后清空）时游标失配：从头处理
  if (patchCursor > stream.length) patchCursor = 0;
  // 只处理属于本会话的补齐：单屏 + 分屏多个实例都 watch 这条流，别的会话的消息不在本列表里
  let growing: SessionMessage | undefined;
  for (; patchCursor < stream.length; patchCursor++) {
    if (stream[patchCursor].sessionId !== props.sessionId) continue;
    invalidateRowHeight(stream[patchCursor].message);
    growing = stream[patchCursor].message; // 同一帧多次补齐取最后一条即可
  }
  if (!growing) return;
  rowsVersion.value++;
  queueMeasure();
  // 跟随中：贴住"正在增长的那条"而不是列表底部——它可能排在列表中部，
  // 贴底部会让用户看不到最新内容（自动滚动的直觉是"跟着正在发生的事走"）。
  // 但增长行后面若已经排了更新的行（如紧接着的 TX），"正在发生的事"就是那些新行——
  // 此时贴增长行会把 scrollTop 从底部往回拽（实测 816→802，dist 61px），应贴底。
  if (props.autoScroll && !followPaused) {
    void nextTick(() => {
      // 贴底后增长行仍完整可见（底边在视口内）→ 贴底，两边都看得到；
      // 否则（增长行在列表中部、会被推出视口）→ 贴增长行。用 target 贴底位置预判，不实际滚动。
      const el = flowEl.value;
      const rows = visibleRows.value;
      if (!el || rows[rows.length - 1] === growing) { stickToRow(growing); return; }
      const i = rows.indexOf(growing);
      const want = Math.max(0, el.scrollHeight - el.clientHeight);
      const growingBottomAtBottom = prefixTo(i) + heightAt(i); // 贴底后增长行底边的绝对位置
      const topAtBottom = want; // 贴底后视口顶边的绝对位置
      // 容差 2px（像素）：底边恰在视口顶边附近时视为"仍可见"。注意 OVERSCAN 是行数不是像素，不能混用。
      if (growingBottomAtBottom > topAtBottom - 2) stickToBottom();
      else stickToRow(growing);
    });
  }
});

// 按帧同步：数组身份变化（切换会话）或长度变化都触发，等长切换不会复用旧数据
watch([() => props.messages, () => props.messages.length], syncVisible, { flush: 'pre', immediate: true });

const isEmpty = computed(() => {
  rowsVersion.value;
  return visibleRows.value.length === 0;
});

// 少量消息时保持原来的终端式“贴底”观感：窗口显示在可视区底部；
// 超过一屏后交给正常滚动位置控制，不影响虚拟索引。
// 高度用**内容盒**（clientHeight 去掉上下 padding）：clientHeight 含 padding，
// 按它算出的 margin 会让 scrollHeight 比 clientHeight 多出一个 padding 之和——
// 内容不足一屏时也出现一条只能拉 16px 的"假滚动条"（实测 gap=16 且拉到底被夹回）。
const PAD_Y = 16; // .message-flow padding 8px × 2（与样式保持一致）
const bottomGap = computed(() => {
  version.value;
  viewH.value;
  scrollTop.value;
  // 再留 1px：行高整数化/estimated→实测的细微误差不会把 scrollHeight 顶过 clientHeight
  return scrollTop.value === 0 ? Math.max(0, viewH.value - PAD_Y - totalHeight() - 1) : 0;
});

// ==================================================================
// 虚拟滚动：只渲染视口内的若干行，其余用占位高度撑开。
// 为什么必须这样做：实测同一份数据、只把 DOM 行数从 9000 减到 700，单条刷新延迟
// 24.8ms → 15.9ms——浏览器端“追加一行”的成本随已有 DOM 行数增长（与 flex/block 布局无关）。
// 行高不定（日志会折行），因此按行记录实测高度，用「分块前缀和」把
// “滚动位置 ↔ 行下标”的换算压到 O(总行数/128 + 128)，10 万行也不随行数变慢。
// ==================================================================
const BLOCK = 128; // 前缀和分块大小（2 的幂，便于用移位取块号）
// 未测量行的估计高度：由字号 + 是否显示标签推导。实测两套线性关系（误差 ≤1px）：
//   标签显示（时间戳 + 方向/前缀两行）：12px→38、14px→44、16px→49、18px→55  ⇒ 3.05*字号+1.3
//   只有正文（标签隐藏）        ：12px→22、14px→25、16px→28、18px→31  ⇒ 1.5*字号+4
// 硬编码单一常数会让首遍扫描低估 10%~25%（标签关时更严重），之后由中位数样本继续修正。
const estimateFor = (fontPx: number, withMeta: boolean) =>
  withMeta ? Math.round(3.05 * fontPx + 1.3) : Math.round(1.5 * fontPx + 4);
const OVERSCAN = 6; // 视口上下各多渲染几行，避免快速滚动出现空白

let hArr = new Float64Array(4096); // 每行实测高度；0 = 未测量（按 estH 计）
// 当前估计行高：初值按**用户实际**的字号/标签开关算（都是持久化的，挂载时已是最终值）。
// 之前硬编码 14px+标签：默认字号 12 下每行高估 3px，13 行就多出 40px——出现假滚动条，
// 且用户第一次拖动触发测量时滚动范围中途收缩、scrollTop 被夹回（"滚动条拉不下去/弹回"的根因之一）。
let estH = estimateFor(fontSize.value, showMessageMeta.value);
let blkSum = new Float64Array(32); // 每块的高度和（与 heightAt 严格一致）
let blkMeasured = new Uint32Array(32); // 每块中“已测量”的行数（用于估计值调整）
// 行高样本环，估计值取**中位数**：不用均值——像“一次发 3000 行”生成的巨型 TX 行这种离群值
// 会把均值带飞，并形成“估算↑→未测行虚高→均值↑”的正反馈（实测总高度会涨到 8 倍）。
const SAMPLE_MAX = 64;
const sampleBuf = new Float64Array(SAMPLE_MAX);
let sampleCount = 0;
let samplePos = 0;
// 每行最多贡献一个样本：就地增长的行（半行兜底 / 超长折行）每次补齐都会重测，
// 若反复入样，样本环会被同一行越来越大的一串高度占满，中位数被拉着上涨 →
// estH 一跳，所有未测量行的占位高度一起变，总高度瞬间涨几万像素（实测 3000 行时 +53,280px）。
// 表现为"整片列表突然刷新 + 滚动位置跳走"，因此按行去重。
let sampled = new Uint8Array(4096);
let nRows = 0; // 已登记行数（与 visibleRows 对齐）
let headId = ''; // 索引对应的首行 id：首行变了（裁剪/换会话）就整体重建
let measureQueued = false; // 渲染后测量只排队一次，避免 watch 回调堆积

// 块 b 的行数（末块可能不满）
const blockCount = (b: number) => Math.min(BLOCK, Math.max(0, nRows - (b << 7)));

const ensureCap = (n: number) => {
  if (hArr.length >= n) return;
  let cap = hArr.length;
  while (cap < n) cap *= 2;
  const nextH = new Float64Array(cap);
  nextH.set(hArr);
  hArr = nextH;
  const nextB = new Float64Array(Math.ceil(cap / BLOCK) + 1);
  nextB.set(blkSum);
  blkSum = nextB;
  const nextM = new Uint32Array(Math.ceil(cap / BLOCK) + 1);
  nextM.set(blkMeasured);
  blkMeasured = nextM;
  const nextS = new Uint8Array(cap);
  nextS.set(sampled);
  sampled = nextS;
};

const heightAt = (i: number) => hArr[i] || estH;

// 索引与列表结构对齐：只追加（最常见）、结构变化（裁剪/换会话）则整体重建
const syncIndex = () => {
  const rows = visibleRows.value;
  const rebuilt = rows.length < nRows || (nRows > 0 && rows[0]?.id !== headId);
  if (rebuilt) {
    nRows = 0;
    sampleCount = 0;
    samplePos = 0;
    blkMeasured.fill(0);
    sampled.fill(0); // 行下标重排：样本去重标记随之作废（否则新行永不入样）
  }
  if (rows.length !== nRows) {
    ensureCap(rows.length);
    if (rebuilt) blkSum.fill(0);
    for (let i = nRows; i < rows.length; i++) {
      hArr[i] = 0;
      blkSum[i >> 7] += estH;
    }
    nRows = rows.length;
    rebuildTree();
  }
  headId = rows[0]?.id ?? '';
};

// 估计值滚动更新：取已测样本的**中位数**，并把变化量只摊到“未测量行”上（O(块数)）。
// 用中位数而不是均值，避免巨型行（一次发几千行）把估计值带偏。
const rebalanceEstimate = () => {
  if (sampleCount < 8) return false; // 样本太少不调，避免被最初几行带偏
  const sorted = Array.from(sampleBuf.subarray(0, sampleCount)).sort((a, b) => a - b);
  const median = sorted[Math.floor(sorted.length / 2)];
  const next = Math.min(400, Math.max(8, Math.round(median)));
  const delta = next - estH;
  if (Math.abs(delta) < 2) return false;
  estH = next;
  const blocks = (nRows >> 7) + 1;
  for (let b = 0; b < blocks; b++) {
    const unmeasured = blockCount(b) - blkMeasured[b];
    if (unmeasured > 0) blkSum[b] += delta * unmeasured;
  }
  rebuildTree();
  return true;
};

// 行 i 之前的高度和。块前缀使用 Fenwick 树，更新/查询 O(log 块数）；
// 否则 10 万行约 782 块，滚动时每帧重复线性求和会重新引入 O(n) 成本。
let tree = new Float64Array(32);
const treeAdd = (index: number, delta: number) => {
  for (let i = index + 1; i < tree.length; i += i & -i) tree[i] += delta;
};
const treePrefix = (count: number) => {
  let sum = 0;
  for (let i = count; i > 0; i -= i & -i) sum += tree[i];
  return sum;
};
const rebuildTree = () => {
  tree = new Float64Array(blkSum.length);
  for (let b = 0; b < blkSum.length; b++) treeAdd(b, blkSum[b]);
};
const prefixBlock = (block: number) => treePrefix(Math.min(block, blkSum.length));
const prefixTo = (i: number) => {
  const block = i >> 7;
  let sum = prefixBlock(block);
  for (let k = block << 7; k < i; k++) sum += heightAt(k);
  return sum;
};

// 总高度
const totalHeight = () => treePrefix(nRows >> 7) + (() => {
  let sum = 0;
  for (let i = (nRows >> 7) << 7; i < nRows; i++) sum += heightAt(i);
  return sum;
})();

// 高度坐标 → 行下标（块前缀上二分定位 + 块内线性）
const rowAtY = (y: number) => {
  if (y <= 0) return 0;
  const blocks = (nRows >> 7) + 1;
  // 找第一个“前缀和 > y”的块：lo 之前完整包含，hi 之后包含目标行
  let lo = 0;
  let hi = blocks;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (prefixBlock(mid + 1) <= y) lo = mid + 1;
    else hi = mid;
  }
  let acc = prefixBlock(lo);
  let i = lo << 7;
  const end = Math.min(nRows, (lo + 1) << 7);
  while (i < end && acc + heightAt(i) <= y) {
    acc += heightAt(i);
    i++;
  }
  return Math.min(i, Math.max(0, nRows - 1));
};

// 记录实测行高并同步分块和。估计值的调整统一由 rebalanceEstimate() 在测量批次结束时做，
// 避免“拿单个样本整体重建”带来的偏差（首个样本可能是超长折行行）。
const setHeight = (i: number, value: number) => {
  if (i >= nRows || value <= 0) return false;
  const b = i >> 7;
  const old = hArr[i] || estH;
  // offsetHeight 是整数：不做 0.5px 忽略阈值，避免 10 万行的累计误差
  if (value === old) return false;
  if (!hArr[i]) {
    // 第一次测到这一行：登记块内已测数，并把高度放进中位数样本环
    blkMeasured[b] += 1;
    // 同一行只入样一次（见 sampled 注释）：否则就地增长的行会把中位数越拉越高
    if (!sampled[i]) {
      sampled[i] = 1;
      sampleBuf[samplePos] = value;
      samplePos = (samplePos + 1) % SAMPLE_MAX;
      if (sampleCount < SAMPLE_MAX) sampleCount += 1;
    }
  }
  hArr[i] = value;
  blkSum[b] += value - old;
  treeAdd(b, value - old);
  return true;
};

// 就地增长的行（半行兜底后数据继续到达）：内容变长 → 之前实测的行高作废。
// 把它退回"未测量"状态，下一次 measureRows 会按新内容重测并修正占位高度；
// 已经滚过去的行不在这里处理（未渲染就不占内存，滚回来时本来就会重测）。
const invalidateRowHeight = (row: SessionMessage) => {
  const i = visibleRows.value.indexOf(row);
  if (i < 0 || !hArr[i]) return;
  const b = i >> 7;
  blkSum[b] -= hArr[i] - estH;
  treeAdd(b, estH - hArr[i]);
  blkMeasured[b] -= 1;
  hArr[i] = 0;
  version.value++;
};

// ---------- 视口与窗口 ----------
const flowEl = ref<HTMLElement | null>(null);
const windowEl = ref<HTMLElement | null>(null);
const scrollTop = ref(0);
const viewH = ref(600);
const version = ref(0); // 行数或行高变化后触发窗口重算

// ---------- 阅读位置锚点 ----------
// 整表重建（裁剪最早的行 / 切换会话）或高度整体失效（字号、标签、宽度变化）时，
// 已测高度会被清空、总高度随之改变；scrollTop 数值不变但指向的内容变了，视野就会"跳走"。
// 这里在结构变化前记住"视口顶部那一行 + 它距视口顶的偏移"，重建完再把它贴回原处。
// 用 DOM 实测而不是高度索引：重建瞬间索引已经不可信。
type ViewAnchor = { id: string; offset: number };

function captureViewAnchor(): ViewAnchor | null {
  const el = flowEl.value;
  const wrap = windowEl.value;
  if (!el || !wrap) return null;
  const nodes = wrap.querySelectorAll<HTMLElement>('.flow-line');
  if (!nodes.length) return null;
  const fr = el.getBoundingClientRect();
  const scale = parseFloat(document.documentElement.style.zoom) || 1;
  const topEdge = fr.top + el.clientTop * scale;
  for (const node of Array.from(nodes)) {
    const rect = node.getBoundingClientRect();
    if (rect.bottom <= topEdge) continue; // 完全在视口上方
    const id = node.dataset.id;
    if (!id) return null;
    return { id, offset: (rect.top - fr.top) / scale - el.clientTop };
  }
  return null;
}

function restoreViewAnchor(anchor: ViewAnchor | null) {
  if (!anchor) return;
  const el = flowEl.value;
  const wrap = windowEl.value;
  if (!el || !wrap) return;
  const node = wrap.querySelector<HTMLElement>(`.flow-line[data-id="${CSS.escape(anchor.id)}"]`);
  if (!node) return; // 锚点行已不在窗口里（被裁掉或未渲染）：保持现状，不做猜测
  const fr = el.getBoundingClientRect();
  const scale = parseFloat(document.documentElement.style.zoom) || 1;
  const rowTop = (node.getBoundingClientRect().top - fr.top) / scale - el.clientTop;
  const delta = rowTop - anchor.offset;
  if (Math.abs(delta) < 0.5) return;
  selfScrollUntil = performance.now() + 120;
  el.scrollTop += delta;
  scrollTop.value = el.scrollTop;
  version.value++; // 视口移动后重算窗口
}

// 结构重建前把 scrollTop 拉回"锚点行仍在原处"的位置：
// 否则锚点行会随被裁掉的两万行一起移出渲染窗口，DOM 锚点根本找不到它。
// dropVis = 被裁掉的**可见行数**；用旧高度索引取这些行的高度和（本调用必须早于 syncIndex 重建索引）。
function compensateRemovedRows(dropVis: number) {
  const el = flowEl.value;
  if (!el || dropVis <= 0) return;
  const removed = prefixTo(dropVis);
  if (removed <= 0) return;
  selfScrollUntil = performance.now() + 120;
  el.scrollTop = Math.max(0, el.scrollTop - removed);
  scrollTop.value = el.scrollTop;
}

// 行 id → 下标（重建前后各查一次，用来算被裁掉了多少可见行）
function indexOfId(rows: SessionMessage[], id: string) {
  for (let i = 0; i < rows.length; i++) if (rows[i].id === id) return i;
  return -1;
}

const range = computed(() => {
  version.value;
  rowsVersion.value; // 原地追加后靠版本号重算窗口
  syncIndex();
  const n = nRows;
  if (n === 0) return { start: 0, end: 0, padTop: 0, total: 0 };
  const top = scrollTop.value - OVERSCAN * estH;
  const bottom = scrollTop.value + viewH.value + OVERSCAN * estH;
  const start = rowAtY(Math.max(0, top));
  const end = Math.min(n, rowAtY(Math.max(0, bottom)) + 1);
  return { start, end, padTop: prefixTo(start), total: totalHeight() };
});

const windowRows = computed(() => {
  rowsVersion.value; // 原地追加也要重算窗口
  return visibleRows.value.slice(range.value.start, range.value.end);
});

// 渲染后测量真实行高：修正占位高度，避免长行折行后滚动位置漂移。
// 高度修正会改变总高度：如果测量前用户就在底部（跟随中，或手动拉到底），测量后必须再贴一次，
// 否则会停在“按旧估算高度算出的底部”，差出十几行（手动滚动路径没有跟随逻辑兜底）。
const measureRows = () => {
  const wrap = windowEl.value;
  if (!wrap || nRows === 0) return;
  const els = wrap.querySelectorAll<HTMLElement>('.flow-line');
  if (els.length === 0) return;
  const el = flowEl.value;
  const wasAtBottom = el ? atBottom(el) : false;
  const start = range.value.start;
  let changed = false;
  for (let k = 0; k < els.length; k++) {
    if (setHeight(start + k, els[k].offsetHeight)) changed = true;
  }
  // 批次结束后按已测均值滚动更新估计值（只影响未测量的行）
  const rebalanced = rebalanceEstimate();
  if (!changed && !rebalanced) return;
  version.value++;
  // 高度修正要等 DOM 按新的占位高度重排后才生效：此刻读到的 scrollHeight 还是旧值。
  // 推迟到下一帧再贴底/刷新按钮状态——否则「↓ 最新」会按旧几何滞留
  //（内容已不足一屏、滚动条已消失，按钮却还在）。
  void nextTick(() => {
    const cur = flowEl.value;
    if (!cur) return;
    // 正在跟住某条增长行：测量改变了前面行的占位高度，行位置随之漂移，重新贴它
    if (stickingRow && props.autoScroll && !followPaused) {
      stickToRow(stickingRow);
      return;
    }
    if (wasAtBottom && cur.scrollHeight - cur.scrollTop - cur.clientHeight > 2) {
      setScrollTop(cur, cur.scrollHeight);
    }
    updateScrollState();
  });
};

// ---------- 滚动 / 跟随 ----------
// "↓ 最新"按钮带滞回：距底 >60px 出现、<4px 才消失，
// 避免临界距离反复横跳导致的按钮闪烁（接收抖动的来源之一）
const showJump = ref(false);
let scrollRaf = 0;
// 跟随暂停态：autoScroll 开启时用户向上翻看即暂停跟随（与工具栏 tooltip 的描述一致），
// 滚回底部或点「↓ 最新」后恢复。没有这个状态，用户一上翻就会被新数据拽回底部。
let followPaused = false;
// 程序化写 scrollTop 的窗口期：窗口内的 scroll 事件不算“用户上翻”，
// 否则贴底与高度修正时浏览器回夹滚动位置会被误判成用户滚动，跟随会被永久暂停。
let selfScrollUntil = 0;

const atBottom = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight <= 4;

// 统一出口：写滚动位置并标记“这是我们自己滚的”（下一帧结束前有效）
const setScrollTop = (el: HTMLElement, top: number) => {
  selfScrollUntil = performance.now() + 120;
  el.scrollTop = top;
};

const updateScrollState = () => {
  scrollRaf = 0;
  const el = flowEl.value;
  if (!el) return;
  scrollTop.value = el.scrollTop;
  viewH.value = el.clientHeight;
  if (atBottom(el)) followPaused = false;
  else if (props.autoScroll && performance.now() > selfScrollUntil) {
    // 非程序化滚动且离开了底部 = 用户在翻看历史 → 暂停跟随
    followPaused = true;
  }
  const dist = el.scrollHeight - el.scrollTop - el.clientHeight;
  showJump.value = el.scrollHeight > el.clientHeight + 2 && (dist > 60 || (showJump.value && dist > 4));
};

const onScroll = () => {
  if (!scrollRaf) scrollRaf = requestAnimationFrame(updateScrollState);
  queueMeasure(); // 滚动窗口变化后也需要测量新进入视口的行
};

// 贴底：估算行高会让 scrollHeight 偏小，测量修正后需要再校正一次，
// 否则「↓ 最新」会停在离底部几十像素的位置（用户看到最后一条被截断）。
const stickToBottom = (force = false) => {
  const el = flowEl.value;
  if (!el) return;
  stickingRow = undefined; // 新行追加/回底：结束对增长行的跟随，回到贴列表底部
  const keepGoing = () => force || (props.autoScroll && !followPaused);
  setScrollTop(el, el.scrollHeight);
  updateScrollState();
  queueMeasure();
  // 行高是渲染后逐批实测的：总高度可能连续几帧继续变大，只校正一次会留下
  // 4~60px 的“残差死区”（既回不到底、又不到出现「↓ 最新」的阈值）。连续校正到稳定，最多 3 帧。
  let tries = 0;
  const again = () => {
    const cur = flowEl.value;
    if (!cur || !keepGoing()) return;
    if (cur.scrollHeight - cur.scrollTop - cur.clientHeight > 2 && tries < 3) {
      tries += 1;
      setScrollTop(cur, cur.scrollHeight);
      updateScrollState();
      queueMeasure();
      requestAnimationFrame(again);
    }
  };
  requestAnimationFrame(again);
};

// 跟随一条"正在增长"的消息（半行兜底后就地补齐）：
// 它可能在列表中部（首次兜底入库时 TX 还没发完），贴列表底部会让它在视口外"消失"。
// 目标是让该行的**底边**贴住视口底边：行比视口矮时整行可见，比视口高时看到它的最新一截。
// 位置用 DOM 实测（行已渲染在窗口层里）：补齐后该行的高度索引已被退回估计值，
// 按 prefixTo/heightAt 算会偏低几十像素；getBoundingClientRect 是渲染后的真实值。
const stickToRow = (row: SessionMessage) => {
  const el = flowEl.value;
  const wrap = windowEl.value;
  if (!el || !wrap) return;
  if (!(props.autoScroll && !followPaused)) return;
  const i = visibleRows.value.indexOf(row);
  if (i < 0) {
    // 不在本列表（已清空/裁剪/切换会话）：结束跟随，交给普通贴底
    if (stickingRow === row) stickingRow = undefined;
    return;
  }
  stickingRow = row;
  stickingRowAt = performance.now();
  // 行可能不在当前窗口切片里（被后面的 TX 挤出视口）：先把窗口滚到包含它的位置。
  // 按消息 id 找 DOM 节点（而不是按索引）：range 已重算而 DOM 未同步时，索引会指到别的行。
  const target = () => {
    const node = wrap.querySelector<HTMLElement>(`.flow-line[data-id="${CSS.escape(row.id)}"]`);
    if (!node) return prefixTo(i) + estH - el.clientHeight; // 未渲染：按索引估算，渲染后再校正
    const fr = el.getBoundingClientRect();
    const nr = node.getBoundingClientRect();
    // getBoundingClientRect 是视觉像素（含根节点 zoom），scrollTop/clientHeight 是布局像素：
    // 用根节点的 zoom 折回布局像素（App.vue 写在 style 上的那个值，精确；computed 值在部分引擎会被序列化）。
    // 不能拿 rect.width/clientWidth 反推——zoom 下边框是亚像素
    //（1px 边框视觉宽 0.78px、clientLeft 却取整为 1），反推会偏 3%，300px 处就差十几像素。
    const scale = parseFloat(document.documentElement.style.zoom) || 1;
    const rowBottom = (nr.bottom - fr.top) / scale - el.clientTop; // 行底边相对 padding edge 的布局像素
    return Math.max(0, Math.min(rowBottom + el.scrollTop - el.clientHeight, el.scrollHeight - el.clientHeight));
  };
  setScrollTop(el, target());
  updateScrollState();
  queueMeasure();
  let tries = 0;
  const again = () => {
    const cur = flowEl.value;
    if (!cur || !(props.autoScroll && !followPaused)) return;
    const want = target();
    // 测量会让行高/前缀和变化：目标位置随之修正，直到稳定（最多 4 帧）
    if (Math.abs(cur.scrollTop - want) > 2 && tries < 4) {
      tries += 1;
      setScrollTop(cur, want);
      updateScrollState();
      queueMeasure();
      requestAnimationFrame(again);
    }
  };
  requestAnimationFrame(again);
};

// 用户点「↓ 最新」：清暂停态、回到底部，并请父组件恢复跟随（等价于重新打开自动滚动）
const scrollToBottom = () => {
  followPaused = false;
  emit('follow');
  stickToBottom();
};

// Ctrl+滚轮：以 1px 步进缩放消息字号。
// 普通滚轮不在这里判暂停：滚轮真正滚动时会产生 scroll 事件，由 updateScrollState 统一判断
//（“非程序化滚动且离开底部”才暂停）。这样在内容不足一屏时滚轮不会误暂停跟随。
const onWheel = (e: WheelEvent) => {
  if (!e.ctrlKey) return;
  e.preventDefault();
  const next = fontSize.value + (e.deltaY < 0 ? 1 : -1);
  fontSize.value = Math.min(22, Math.max(11, next));
};

// 新消息到达：列表结构变化 → 重算窗口；自动滚动时贴底。
// flush:'post'：与本批 DOM 更新同一帧内完成滚动写入（与旧实现同款，避免底部抖动）。
watch(
  rowsVersion,
  () => {
    version.value++;
  },
  { flush: 'pre' }
);

watch(
  rowsVersion,
  () => {
    const el = flowEl.value;
    if (!el) return;
    // 跟随时贴底并在测量后校正；非跟随（或用户已上翻暂停）时也要测量新行并刷新按钮状态——
    // 否则内容增长后「↓ 最新」不会出现，且首批渲染的行永远停在估计高度
    //（自动滚动默认关闭，这正是每个新建会话的初始路径）。
    // 正在跟住增长行时贴它而不是贴列表底部：两者会互相拉扯（贴底把行推出视口、贴行又拉回），
    // 表现为 scrollTop 每帧在两个值之间振荡（实测 145 ↔ 160）。
    // 只在增长行"仍在增长"时跟它（500ms 内有补齐）：它停了之后来的新行才是"正在发生的事"。
    if (props.autoScroll && !followPaused) {
      if (stickingRow && performance.now() - stickingRowAt < 500) stickToRow(stickingRow);
      else stickToBottom();
    } else {
      updateScrollState();
      queueMeasure();
    }
  },
  { flush: 'post' }
);

// 每次渲染后测量；高度修正会触发下一轮窗口重算（收敛即停止）。
// 统一排队而不是 watch(range)：range 的 computed 对象在滚动时每帧变化，
// 多次 nextTick 回调会在同一批里重复测量，反而放大成本。
const queueMeasure = () => {
  if (measureQueued) return;
  measureQueued = true;
  void nextTick(() => {
    measureQueued = false;
    measureRows();
  });
};

// 字号/标签/宽度变化会让折行高度失效：已测高度全部重置，并按当前锚点重测。
// estH 与“已测行统计”必须一起复位：否则旧字号阶段测出的大行高会继续当作未渲染行的估计值，
// 让 scrollHeight 虚增（滚动条偏长、贴底失效）。
const invalidateHeights = () => {
  // 高度整体失效：跟随状态下由 stickToBottom 兜底，否则靠锚点把阅读位置钉住
  const anchor = props.autoScroll && !followPaused ? null : captureViewAnchor();
  estH = estimateFor(fontSize.value, showMessageMeta.value);
  sampleCount = 0;
  samplePos = 0;
  blkMeasured.fill(0);
  sampled.fill(0);
  if (nRows > 0) hArr.fill(0, 0, nRows);
  for (let b = 0; b < blkSum.length; b++) blkSum[b] = blockCount(b) * estH;
  rebuildTree();
  version.value++;
  queueMeasure();
  // 字号/标签变化后行高整体改变：贴底要走 stickToBottom（多帧校正），
  // 只写一次 scrollTop 会停留在“按旧高度算出的底部”，差出整屏。
  const el = flowEl.value;
  if (el && props.autoScroll && !followPaused) {
    void nextTick(() => {
      queueMeasure();
      stickToBottom();
    });
  } else if (anchor) {
    void nextTick(() => {
      restoreViewAnchor(anchor);
      queueMeasure();
    });
  }
};
watch([fontSize, showMessageMeta], () => {
  void nextTick(invalidateHeights);
}, { flush: 'post' });

// 容器尺寸变化（窗口缩放/分屏布局切换）时同步视口与溢出状态
let resizeObserver: ResizeObserver | undefined;
let lastWidth = 0;
onMounted(() => {
  const el = flowEl.value;
  if (el) {
    viewH.value = el.clientHeight;
    lastWidth = el.clientWidth;
    resizeObserver = new ResizeObserver(() => {
      viewH.value = el.clientHeight;
      // 视口变化不是用户滚动：标记为"程序化窗口期"，否则视口缩小让内容从"不溢出"变"溢出"、
      // scrollTop 仍为 0 时会被 updateScrollState 误判为"用户上翻"而永久暂停跟随
      selfScrollUntil = performance.now() + 120;
      updateScrollState();
      if (el.clientWidth !== lastWidth) {
        lastWidth = el.clientWidth;
        invalidateHeights(); // 内部会在 nextTick 后重测并贴底
      } else {
        queueMeasure();
        // 跟随中：仅高度变化时也要重新贴底（视口缩小会把底部内容挤出可视区）
        if (props.autoScroll && !followPaused) void nextTick(() => stickToBottom());
      }
    });
    resizeObserver.observe(el);
  }
  queueMeasure();
});
onUnmounted(() => {
  resizeObserver?.disconnect();
  if (scrollRaf) cancelAnimationFrame(scrollRaf);
});

// KeepAlive 切回：缓存期间数据持续入缓冲，等本批 DOM 渲染后再贴底/量行高
onActivated(() => {
  version.value++;
  void nextTick(() => {
    if (props.autoScroll) scrollToBottom();
    else updateScrollState();
    queueMeasure();
  });
});
</script>

<template>
  <div class="flow-wrap">
    <div
      ref="flowEl"
      class="message-flow"
      :style="{ fontSize: fontSize + 'px' }"
      @scroll.passive="onScroll"
      @wheel="onWheel"
    >
      <div v-if="isEmpty" class="flow-empty">等待接收数据</div>
      <!-- 占位层：总高度由行高索引撑开；窗口层只渲染视口附近的行 -->
      <div v-else class="flow-space" :style="{ height: range.total + 'px', marginTop: bottomGap + 'px' }">
        <div
          ref="windowEl"
          class="flow-window"
          :style="{ transform: `translate3d(0, ${Math.round(range.padTop)}px, 0)` }"
        >
          <MessageChunk :rows="windowRows" :hide-meta="!showMessageMeta" />
        </div>
      </div>
    </div>
    <button
      v-if="showJump"
      class="jump-bottom"
      title="滚动到最新数据"
      @click="scrollToBottom"
    >
      ↓ 最新
    </button>
  </div>
</template>

<style scoped>
.flow-wrap {
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
}

.jump-bottom {
  position: absolute;
  right: 14px;
  bottom: 14px;
  z-index: 5;
  padding: 5px 12px;
  background: rgba(59, 111, 212, 0.92);
  color: #ffffff;
  box-shadow: 0 4px 12px rgba(0, 0, 0, 0.3);
}

.message-flow {
  flex: 1;
  min-height: 0;
  overflow: auto;
  /* block 布局：追加行时不必重排全部子项 */
  display: block;
  border: 1px solid rgba(23, 26, 33, 0.1);
  border-radius: 6px;
  /* 跟随主题：浅色浅底深字 */
  background: #f8f9fb;
  color: #23262b;
  padding: 8px;
  font-size: 12px;
  scrollbar-width: thin;
  scrollbar-color: rgba(128, 132, 140, 0.45) transparent;
  /* 滚动条槽位常驻：首次溢出/消失时不再引发整行重排（接收抖动来源之二） */
  scrollbar-gutter: stable;
  /* 关掉浏览器滚动锚定：高度索引修正时浏览器会自己补偿 scrollTop，
     与我们的手动贴底/校正互相抢，表现为“闪一下”。 */
  overflow-anchor: none;
}

/* 占位层：position:relative 让窗口层可以按 padTop 偏移 */
.flow-space {
  position: relative;
}

/* 窗口层：只包含视口附近的行，整体用 transform 定位（不参与布局计算）。
   translate3d + will-change 让浏览器把它放到独立合成层：整层平移不再重绘文字，
   亚像素偏移也已被 Math.round 消掉，避免滚动/追加时的文字抖动与闪烁。 */
.flow-window {
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  will-change: transform;
  contain: layout style paint;
  backface-visibility: hidden;
}

.message-flow::-webkit-scrollbar {
  width: 8px;
}

.message-flow::-webkit-scrollbar-thumb {
  background: rgba(128, 132, 140, 0.45);
  border-radius: 4px;
}

.message-flow::-webkit-scrollbar-track {
  background: transparent;
}

.flow-empty {
  color: #6b7280;
  text-align: center;
  padding: 24px 0;
}

/* 深色主题：容器配色（行内配色在 MessageChunk.vue 里） */
.theme-dark .message-flow {
  background: #1a1b1e;
  border-color: rgba(255, 255, 255, 0.09);
  color: #d6d9de;
}

.theme-dark .flow-empty {
  color: #6f737a;
}
</style>
