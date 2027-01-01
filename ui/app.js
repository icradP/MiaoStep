// SPDX-License-Identifier: AGPL-3.0-only
'use strict';

(() => {
  const hashParams = new URLSearchParams(location.hash.replace(/^#/, ''));
  const TOKEN = hashParams.get('token') || '';

  async function rpc(cmd, args = {}) {
    let resText;
    if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.miaostep) {
      const reply = await window.webkit.messageHandlers.miaostep.postMessage(JSON.stringify({ cmd, args }));
      resText = typeof reply === 'string' ? reply : JSON.stringify(reply);
    } else {
      const headers = { 'Content-Type': 'application/json' };
      if (TOKEN) headers['X-Miao-Token'] = TOKEN;
      const resp = await fetch('/api/rpc', {
        method: 'POST',
        headers,
        body: JSON.stringify({ cmd, args }),
      });
      resText = await resp.text();
    }
    const parsed = JSON.parse(resText);
    if (!parsed.ok) throw new Error(parsed.error || '操作失败');
    return parsed.data;
  }

  async function fetchRgba(path) {
    const sep = path.includes('?') ? '&' : '?';
    const url = TOKEN ? `${path}${sep}token=${encodeURIComponent(TOKEN)}` : path;
    const resp = await fetch(url);
    if (!resp.ok) throw new Error('帧数据加载失败');
    return await resp.arrayBuffer();
  }

  function paintRgbaCanvas(canvas, buffer, size) {
    if (!canvas || buffer.byteLength !== size * size * 4) return;
    if (canvas.width !== size) canvas.width = size;
    if (canvas.height !== size) canvas.height = size;
    const ctx = canvas.getContext('2d');
    ctx.putImageData(new ImageData(new Uint8ClampedArray(buffer), size, size), 0, 0);
  }

  const $ = (id) => document.getElementById(id);
  // Only the embedded WebView2 host owns a window. A browser tab and
  // WKWebView retain their own controls and drag regions.
  const host = hashParams.get('host') === 'win32' && window.chrome?.webview;
  if (host) {
    document.documentElement.classList.add('win-frame');
    $('windowControls').hidden = false;
    const maximize = document.querySelector('[data-window="maximize"]');
    const theme = matchMedia('(prefers-color-scheme: dark)');
    const sendTheme = () => host.postMessage(theme.matches ? 'dark' : 'light');
    theme.addEventListener('change', sendTheme);
    sendTheme();
    let closing = false;
    async function requestClose() {
      if (closing) return;
      closing = true;
      document.activeElement?.blur();
      finishRecording();
      if (pendingSave) scheduleSave(true);
      await Promise.race([saveQueue, new Promise(resolve => setTimeout(resolve, 1200))]);
      host.postMessage('close');
    }
    host.addEventListener('message', ({data}) => {
      if (data === 'closing') return requestClose();
      if (data !== 'maximized' && data !== 'restored') return;
      const full = data === 'maximized';
      maximize.title = full ? '还原' : '最大化';
      maximize.setAttribute('aria-label', maximize.title);
      maximize.firstElementChild.toggleAttribute('hidden', full);
      maximize.lastElementChild.toggleAttribute('hidden', !full);
    });
    $('windowControls').addEventListener('click', event => {
      const action = event.target.closest('button')?.dataset.window;
      if (action === 'close') requestClose();
      else if (action) host.postMessage(action);
    });
    host.postMessage('ready');
  }
  let toastTimer = 0;
  function toast(msg) {
    const el = $('toast');
    el.textContent = msg;
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => { el.hidden = true; }, 3200);
  }

  const SVG_NS = 'http://www.w3.org/2000/svg';
  const ICON_PATHS = {
    brush: [['path', { d: 'M11.8 2.2L13.8 4.2L6.1 11.9L3.2 12.8L4.1 9.9L11.8 2.2Z' }]],
    erase: [
      ['path', { d: 'M9.6 3.1L13.4 6.9L7.4 12.9H3.8L2.5 11.6L9.6 3.1Z' }],
      ['path', { d: 'M6.8 12.9H13.5' }],
    ],
    eyedrop: [
      ['path', { d: 'M10.5 2.5L13.5 5.5L11.4 7.6L8.4 4.6L10.5 2.5Z' }],
      ['path', { d: 'M8.9 5.1L3.3 10.7V12.7H5.3L10.9 7.1' }],
    ],
    orbit: [
      ['circle', { cx: '8', cy: '8', r: '5.3' }],
      ['ellipse', { cx: '8', cy: '8', rx: '5.3', ry: '2.2' }],
    ],
    move: [
      ['path', { d: 'M8 2.3V13.7M2.3 8H13.7' }],
      ['path', { d: 'M6.3 4L8 2.3L9.7 4M6.3 12L8 13.7L9.7 12M4 6.3L2.3 8L4 9.7M12 6.3L13.7 8L12 9.7' }],
    ],
    undo: [
      ['path', { d: 'M6.2 4.2L3.2 7.2L6.2 10.2' }],
      ['path', { d: 'M3.5 7.2H9.8C11.7 7.2 13 8.5 13 10.3C13 12 11.7 13.2 9.8 13.2H7.5' }],
    ],
    redo: [
      ['path', { d: 'M9.8 4.2L12.8 7.2L9.8 10.2' }],
      ['path', { d: 'M12.5 7.2H6.2C4.3 7.2 3 8.5 3 10.3C3 12 4.3 13.2 6.2 13.2H8.5' }],
    ],
    eye: [
      ['path', { d: 'M1.8 8C3.2 5.2 5.5 3.8 8 3.8C10.5 3.8 12.8 5.2 14.2 8C12.8 10.8 10.5 12.2 8 12.2C5.5 12.2 3.2 10.8 1.8 8Z' }],
      ['circle', { cx: '8', cy: '8', r: '1.9' }],
    ],
    eyeOff: [
      ['path', { d: 'M2.4 2.4L13.6 13.6' }],
      ['path', { d: 'M4.3 5C3.3 5.8 2.5 6.8 1.8 8C3.2 10.8 5.5 12.2 8 12.2C9.4 12.2 10.7 11.7 11.8 10.9' }],
      ['path', { d: 'M6.8 3.9C7.2 3.8 7.6 3.8 8 3.8C10.5 3.8 12.8 5.2 14.2 8C13.8 8.8 13.3 9.5 12.7 10.1' }],
    ],
    plus: [['path', { d: 'M8 3.2V12.8M3.2 8H12.8' }]],
    up: [['path', { d: 'M4.2 9.8L8 6L11.8 9.8' }]],
    down: [['path', { d: 'M4.2 6.2L8 10L11.8 6.2' }]],
    play: [['polygon', { points: '4.8,3.4 12.6,8 4.8,12.6', fill: 'currentColor', stroke: 'none' }]],
    pause: [
      ['rect', { x: '4.4', y: '3.5', width: '2.4', height: '9', rx: '0.6', fill: 'currentColor', stroke: 'none' }],
      ['rect', { x: '9.2', y: '3.5', width: '2.4', height: '9', rx: '0.6', fill: 'currentColor', stroke: 'none' }],
    ],
  };

  function iconSvg(name) {
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('viewBox', '0 0 16 16');
    svg.setAttribute('class', 'ico-inline');
    svg.setAttribute('aria-hidden', 'true');
    svg.setAttribute('fill', 'none');
    svg.setAttribute('stroke', 'currentColor');
    svg.setAttribute('stroke-width', '1.5');
    svg.setAttribute('stroke-linecap', 'round');
    svg.setAttribute('stroke-linejoin', 'round');
    for (const [tag, attrs] of ICON_PATHS[name] || []) {
      const node = document.createElementNS(SVG_NS, tag);
      for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
      svg.append(node);
    }
    return svg;
  }

  // --- Metadata Constants ---
  const PAGE_META = {
    fence: ['活动围栏', '划定小猫暂停跟随时的活动范围。'],
    lighting: ['环境光', '为小猫、鼠标球和桌面玩具设置环境色。'],
    yarn: ['球体涂装', '选择球款并绘制贴图。'],
    pointer: ['鼠标与指针', '选择跟随方式、碰撞范围和鼠标外观。'],
    toys: ['玩具库', '切换球款、管理桌面玩具，或安排小猫自己玩球。'],
    updates: ['软件更新', '检查 GitHub 正式版并下载适合当前系统的更新包。'],
    general: ['角色与常规', '选择或管理桌面猫咪，调整画布尺寸、落地投影、指针样式与分级帧率。'],
    actions: ['动作开关', '开关立即生效。黑洞和飞扑可以分别开启，距离与速度在「动作参数」中调节。'],
    motion: ['动作参数', '分别调节黑洞穿梭、跳跃飞扑、滚轮翻滚和摇晃反应。'],
    follow: ['跟随与转向', '控制是否跟随鼠标，调整步速、间距、转向和待机落点。'],
    click: ['点击与拖动', '分别设置鼠标按键拍爪、双键合击、普通拖动、文本划词让位及系统状态动作。'],
    rest: ['待机与休息', '设置坐卧和睡眠时间，调整唤醒与日常小动作。'],
    bubbles: ['互动气泡', '设置哪些时刻弹出气泡，以及小猫会说什么。'],
    shortcuts: ['快捷键', '点按右侧录入组合键。在其他应用中也能使用，按 Esc 取消。'],
    workshop: ['3D 涂装工坊', '由 Rust 渲染核心实时驱动，支持多图层、多姿态 3D 画笔涂抹、比例塑形与配饰编辑。'],
    playground: ['指针与动作', '实测 12 种系统指针、中文划词与拖放避让，回放 24 种标准动作和 6 种玩球动作。'],
  };

  const POSITIONS = ['自动跟随', '右侧', '右下', '下方', '左下', '左侧', '左上', '上方', '右上'];
  const IDLE_POSITIONS = ['角色默认', '右侧', '右下', '下方', '左下', '左侧', '左上', '上方', '右上'];

  const BONES = {
    head: '头部', chest: '胸口', pelvis: '臀部',
    fl: '左前爪', fr: '右前爪', bl: '左后爪', br: '右后爪',
    tail: '尾尖', ear_l: '左耳', ear_r: '右耳',
  };

  const SWATCHES = [
    '#08060c', '#384256', '#7b533e', '#d98a46', '#f4c06f', '#faf6ef', '#ffffff',
    '#ffb5b5', '#e63946', '#f28482', '#84a59d', '#457b9d', '#9b5de5', '#2b2d42',
  ];

  const SAY_GROUPS = [
    {
      title: '通用动作（16 项）',
      items: [
        ['say_click', '单击', '拍到啦'], ['say_combo', '连击', '再来一爪'], ['say_hold', '长按', '先按住喵'],
        ['say_drag', '拖动', '跟我走'], ['say_select', '划词', '圈起来啦'], ['say_scroll', '滚动', '翻个跟头'],
        ['say_shake', '摇动', '尾巴晃晃'], ['say_back', '后退', '退两步'], ['say_run', '快跑', '追上你啦'],
        ['say_stop', '停步', '歇一歇'], ['say_sit', '坐下', '坐会儿'], ['say_groom', '洗脸', '舔舔爪'],
        ['say_doze', '打盹', '打个盹'], ['say_sleep', '睡觉', '呼噜噜'], ['say_wake', '唤醒', '醒啦'],
        ['say_wait', '忙碌', '让我想想'],
      ],
    },
    {
      title: '按键与滚动细分（16 项）',
      items: [
        ['say_left', '主键', '爪印一枚'], ['say_right', '副键', '换爪拍'], ['say_middle', '中键', '两爪一扑'],
        ['say_chord', '双键', '一起按住'], ['say_multi', '多击', '连环拍'], ['say_release', '松开', '松爪啦'],
        ['say_drag_end', '拖完', '放这儿啦'], ['say_select_end', '选完', '选好啦'],
        ['say_drag_pause', '拖动停顿', '要放这儿吗'], ['say_select_pause', '划词停顿', '读到这儿'],
        ['say_scroll_up', '上滚', '往上翻'], ['say_scroll_down', '下滚', '往下翻'],
        ['say_scroll_end', '停滚', '停稳啦'], ['say_soft_shake', '轻摇', '好舒服呀'],
        ['say_hard_shake', '重摇', '晕乎乎'], ['say_text', '文本区', '来写字呀'],
      ],
    },
    {
      title: '移动与系统事件（16 项）',
      items: [
        ['say_move', '起步', '出发喵'], ['say_walk', '慢走', '踮着爪走'], ['say_turn', '急转', '拐个弯'],
        ['say_brake', '急停', '刹住啦'], ['say_reposition', '挪位', '挪一挪'], ['say_lie', '趴下', '趴一会儿'],
        ['say_stretch', '伸展', '伸个懒腰'], ['say_wait_end', '忙完', '好啦'], ['say_edge', '贴边', '到边啦'],
        ['say_resize', '缩放', '拉一拉'], ['say_forbidden', '禁止', '过不去喵'], ['say_link', '链接', '点开看看'],
        ['say_volume_up', '调高音量', '大声点'], ['say_volume_down', '调低音量', '轻一点'],
        ['say_mute', '静音', '嘘'], ['say_unmute', '恢复音量', '听见啦'],
      ],
    },
  ];

  const GALLERY_ACTIONS = [
    ['停步与待机', '停下鼠标，观察四爪收步、呼吸、眨眼与耳尖微动'],
    ['走路', '小幅慢移，朝移动方向转身，四肢交替迈步'],
    ['奔跑', '快速横扫，前后爪交替蹬地起伏，减速转回走路'],
    ['坐下', '跟随时按设定时间坐下。暂停跟随后，停稳会先收腿再坐好。'],
    ['加载忙碌', '头部轻轻摆动，头顶显示加载转轮，移动和拍击照常进行'],
    ['趴下', '伸懒腰后前爪收拢，胸腹贴地并逐渐眯眼打盹'],
    ['睡觉', '长时间静止后闭眼蜷缩，头顶飘起 Zzz'],
    ['轻推睡醒', '入睡后轻移几像素停住，睁眼张望、伸腰起身'],
    ['左爪拍击', '单击主键，左前爪抬起沿弧线拍向指针'],
    ['右爪拍击', '单击副键，右前爪抬起拍向指针'],
    ['双爪合扑', '点按中键或左右键同按，双前爪合扑落点两侧'],
    ['重摇眩晕摔倒', '快速大幅往返摇动，旋转摔倒冒星星后回追鼠标'],
    ['轻摇呼噜转身', '小幅来回轻摇逗猫，眯眼冒爱心与呼噜波纹'],
    ['伸懒腰', '坐姿与趴下之间前爪前伸、背部拱起、尾巴摆动'],
    ['音量喵叫气泡', '默认输出音量变化或静音切换时张嘴弹出气泡'],
    ['向下翻滚', '滚轮向下滚动，蜷成球体向前翻滚落地'],
    ['按住拖动', '双爪贴住指针，移动时始终抬臀，停稳后放下'],
    ['长按保持', '双爪前伸，同时压低胸口、抬高后臀'],
    ['文本划词让位', '在 I 形文本指针处按住拖选，自动留出文字视野'],
    ['向上翻滚', '滚轮向上滚动，反向翻滚落地'],
    ['连续滚动换向', '连续滚动时保持蜷起，移动鼠标可以转弯'],
    ['屏幕边缘避让', '移近屏幕四边与顶角，按实际轮廓向内让位'],
    ['角色招牌造型', '开启坐下与招牌动作：黑猫卷尾、哥伦比亚亮肉垫、芝麻酥抱碗'],
    ['连续快速拍爪', '每次点击都重新抬爪拍下，按住才会伸展抬臀'],
  ];

  const POINTER_MARKS = [
    ['普通', 'default'], ['链接', 'pointer'], ['文字', 'text'], ['等待', 'wait'],
    ['后台忙碌', 'progress'], ['十字', 'crosshair'], ['禁止', 'not-allowed'], ['移动', 'move'],
    ['左右缩放', 'ew-resize'], ['上下缩放', 'ns-resize'], ['左上右下', 'nwse-resize'], ['右上左下', 'nesw-resize'],
  ];

  // --- Global App State ---
  const state = {
    platform: 'macos',
    version: '0.10.1',
    page: 'pointer',
    search: '',
    settings: null,
    defaults: null,
    skins: [],
    skinRev: 1,
    clips: [],
    workshop: null,
    wsTab: 'paint', // 'paint' | 'shape' | 'layers3d' | 'json'
    wsLayerKind: 'marks', // 'marks' | 'parts'
    wsSelected3d: { marks: 0, parts: 0 },
    wsTool: 'brush', // 'brush' | 'erase' | 'eyedrop' | 'orbit' | 'move'
    wsDarkStage: false,
    brush: {
      color: '#e63946',
      radius: 6.0,
      hardness: 0.45,
      opacity: 1.0,
      mirror: true,
    },
    refPhoto: {
      img: null,
      zoom: 100,
      modelOpacity: 75,
      panX: 0,
      panY: 0,
    },
    gallery: {
      skin: '0',
      clip: 0,
      toys: false,
      frame: 0,
      playing: true,
      rate: 1.0,
      subClock: 0,
      lastTick: 0,
      loadingFrame: false,
    },
  };

  let saveTimer = 0;
  let pendingSave = false;
  let saveRevision = 0;
  let saveQueue = Promise.resolve();
  function scheduleSave(immediate = false) {
    clearTimeout(saveTimer);
    pendingSave = true;
    // Serialize writes. A response to an earlier click must never roll back
    // switches the user has changed while that write was in flight.
    const revision = ++saveRevision;
    const run = async () => {
      if (revision !== saveRevision) return;
      try {
        const res = await rpc('save_settings', { settings: state.settings });
        if (revision === saveRevision) state.settings = res.settings;
        if (res.clips) {
          state.clips = res.clips;
          state.gallery.frame = 0;
        }
        updateSidebarHeader();
      } catch (e) {
        toast(e.message);
      } finally {
        if (revision === saveRevision) pendingSave = false;
      }
    };
    const enqueue = () => { saveQueue = saveQueue.then(run); };
    if (immediate) enqueue();
    else saveTimer = setTimeout(enqueue, 120);
  }

  // Parse localized or standard numbers cleanly without misreading grouping separators.
  function parseCleanNumber(raw) {
    let s = String(raw || '').trim().replace(/\s+/g, '');
    if (!s) return NaN;
    if (s.includes(',') && s.includes('.')) {
      if (s.lastIndexOf(',') > s.lastIndexOf('.')) {
        s = s.replace(/\./g, '').replace(',', '.');
      } else {
        s = s.replace(/,/g, '');
      }
    } else if (s.includes(',')) {
      const parts = s.split(',');
      if (parts.length === 2 && parts[1].length <= 2) {
        s = parts[0] + '.' + parts[1];
      } else {
        s = s.replace(/,/g, '');
      }
    }
    const n = Number(s);
    return Number.isFinite(n) ? n : NaN;
  }

  function clampVal(v, min, max) {
    return Math.min(max, Math.max(min, v));
  }

  function formatNum(v, integer = false) {
    if (integer) return String(Math.round(v));
    return String(Math.round(v * 100) / 100);
  }

  function reorderRestSchedule(changedKey) {
    const s = state.settings;
    const keys = ['sit_after', 'stretch_after', 'lie_after', 'sleep_after'];
    const flags = [s.sit, s.stretch, s.lie, s.sleep];
    const idx = Math.max(0, keys.indexOf(changedKey));
    let next = s[keys[idx]];
    for (let i = idx - 1; i >= 0; i--) {
      if (flags[i]) {
        s[keys[i]] = Math.min(s[keys[i]], Math.round((next - 0.5) * 100) / 100);
        s[keys[i]] = Math.max(1, s[keys[i]]);
        next = s[keys[i]];
      }
    }
    let prev = 0;
    const mins = [1, 2, 3, 4];
    for (let i = 0; i < keys.length; i++) {
      if (flags[i]) {
        s[keys[i]] = Math.max(mins[i], Math.round((prev + 0.5) * 100) / 100, s[keys[i]]);
        prev = s[keys[i]];
      }
    }
  }

  // --- DOM Builders ---
  function h(tag, attrs = {}, ...children) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'hidden') el.hidden = Boolean(v);
      else if (k === 'disabled') el.disabled = Boolean(v);
      else if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
      else el.setAttribute(k, String(v));
    }
    for (const child of children.flat()) {
      if (child == null || child === false) continue;
      el.append(child instanceof Node ? child : document.createTextNode(String(child)));
    }
    return el;
  }

  function makeSection(title, rows, footer = '', rightAction = null) {
    const q = state.search.trim().toLowerCase();
    const filtered = q
      ? rows.filter((r) => !r.dataset.search || r.dataset.search.includes(q))
      : rows;
    if (!filtered.length) return null;
    const head = title
      ? h('div', { class: 'section-title' }, h('span', {}, title), rightAction)
      : null;
    const foot = footer ? h('p', { class: 'section-foot' }, footer) : null;
    return h('div', { class: 'section-block' }, head, h('div', { class: 'section-rows' }, filtered), foot);
  }

  function toggleRow(key, title, hint = '', onAfterChange = null) {
    const input = h('input', { type: 'checkbox', 'aria-label': title, 'data-setting': key });
    input.checked = Boolean(state.settings[key]);
    input.addEventListener('change', () => {
      state.settings[key] = input.checked;
      if (onAfterChange) onAfterChange(input.checked);
      scheduleSave(true);
    });
    const row = h(
      'div',
      { class: 'setting-row' },
      h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, title), hint && h('span', { class: 'row-hint' }, hint)),
      h('label', { class: 'switch' }, input, h('span', { class: 'switch-track' }))
    );
    row.dataset.search = `${title} ${hint} ${key}`.toLowerCase();
    return row;
  }

  function sliderRow(key, title, min, max, step, unit, opts = {}) {
    const model = opts.model || (() => state.settings);
    const integer = Boolean(opts.integer);
    const toggleKey = opts.toggleKey || null;
    const hint = opts.hint || '';

    const range = h('input', {
      type: 'range',
      min,
      max,
      step: integer ? 1 : Math.min(step, 0.01),
      'aria-label': title,
    });
    const box = h('input', { type: 'text', class: 'num-box', 'aria-label': title + '数值' });

    const syncControls = (val) => {
      range.value = String(val);
      if (document.activeElement !== box) {
        box.value = formatNum(val, integer);
      }
    };
    syncControls(model()[key]);

    const applyValue = (raw, commit = false) => {
      if (!Number.isFinite(raw)) {
        syncControls(model()[key]);
        return;
      }
      let v = clampVal(raw, min, max);
      v = integer ? Math.round(v) : Math.round(v * 100) / 100;
      opts.beforeChange?.();
      model()[key] = v;
      if (opts.onCommit) opts.onCommit(v, commit);
      syncControls(model()[key]);
      scheduleSave(commit);
    };

    range.addEventListener('input', () => {
      const raw = Number(range.value);
      const snapped = Math.round(raw / step) * step;
      applyValue(snapped, false);
      box.value = formatNum(model()[key], integer);
    });
    range.addEventListener('change', () => {
      scheduleSave(true);
    });

    const stepBy = (dir) => {
      const next = model()[key] + dir * step;
      applyValue(next, true);
      box.value = formatNum(model()[key], integer);
    };

    box.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        applyValue(parseCleanNumber(box.value), true);
        box.blur();
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        stepBy(1);
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        stepBy(-1);
      }
    });
    box.addEventListener('blur', () => {
      applyValue(parseCleanNumber(box.value), true);
      box.value = formatNum(model()[key], integer);
    });

    let leftLabel;
    const ctrls = [range, box, h('span', { class: 'unit-tag' }, unit)];

    const setDisabled = (off) => {
      range.disabled = off;
      box.disabled = off;
    };

    if (toggleKey) {
      const chk = h('input', { type: 'checkbox', 'aria-label': '启用' + title, 'data-setting': toggleKey });
      chk.checked = Boolean(state.settings[toggleKey]);
      setDisabled(!chk.checked);
      chk.addEventListener('change', () => {
        state.settings[toggleKey] = chk.checked;
        setDisabled(!chk.checked);
        if (opts.onToggle) opts.onToggle(chk.checked);
        scheduleSave(true);
      });
      leftLabel = h(
        'div',
        { class: 'row-label-inline' },
        h('label', { class: 'switch' }, chk, h('span', { class: 'switch-track' })),
        h('div', {}, h('div', { class: 'row-title' }, title), hint && h('div', { class: 'row-hint' }, hint))
      );
    } else {
      leftLabel = h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, title), hint && h('span', { class: 'row-hint' }, hint));
    }

    const row = h('div', { class: 'setting-row' }, leftLabel, h('div', { class: 'row-ctrl' }, ctrls));
    row.dataset.search = `${title} ${hint} ${key}`.toLowerCase();
    return row;
  }

  function segmentedRow(key, title, options, hint = '', onChange = null) {
    const seg = h('div', { class: 'segmented' });
    const rebuild = () => {
      seg.replaceChildren();
      for (const [label, val] of options) {
        const btn = h(
          'button',
          {
            type: 'button',
            class: state.settings[key] === val ? 'active' : '',
            onClick: () => {
              state.settings[key] = val;
              if (onChange) onChange(val);
              rebuild();
              scheduleSave(true);
            },
          },
          label
        );
        seg.append(btn);
      }
    };
    rebuild();
    const row = h(
      'div',
      { class: 'setting-row' },
      h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, title), hint && h('span', { class: 'row-hint' }, hint)),
      seg
    );
    row.dataset.search = `${title} ${options.map(([name]) => name).join(' ')} ${hint} ${key}`.toLowerCase();
    return row;
  }

  function selectRow(key, title, options, hint = '', onChange = null) {
    const sel = h('select', { class: 'mac-select', 'aria-label': title });
    for (const [label, val] of options) {
      const opt = h('option', { value: val }, label);
      if (state.settings[key] === val) opt.selected = true;
      sel.append(opt);
    }
    sel.addEventListener('change', () => {
      const raw = sel.value;
      const sample = options[0][1];
      const parsed = typeof sample === 'number' ? Number(raw) : raw;
      state.settings[key] = parsed;
      if (onChange) onChange(parsed);
      scheduleSave(true);
    });
    const row = h(
      'div',
      { class: 'setting-row' },
      h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, title), hint && h('span', { class: 'row-hint' }, hint)),
      sel
    );
    row.dataset.search = `${title} ${hint} ${key}`.toLowerCase();
    return row;
  }

  // --- Sidebar & Thumbnails ---
  async function loadThumbInto(canvas, index) {
    try {
      const buf = await fetchRgba(`/api/skin/thumb?index=${index}&rev=${state.skinRev}`);
      if (!canvas.isConnected) return;
      const raw = h('canvas', {width:160, height:160});
      paintRgbaCanvas(raw, buf, 160);
      // Center the visible silhouette. The ground line and transparent
      // padding in a render are different for each rig.
      const {left,top,right,bottom} = subjectBounds(buf);
      const scale = 140 / Math.max(1, right-left, bottom-top);
      const ctx = canvas.getContext('2d');
      ctx.clearRect(0,0,canvas.width,canvas.height);
      const side = 160/scale;
      ctx.drawImage(raw,(left+right-side)/2,(top+bottom-side)/2,side,side,0,0,canvas.width,canvas.height);
    } catch {
      /* ignore transient thumb cancel */
    }
  }

  function updateSidebarHeader() {
    if (!state.settings) return;
    refreshPortrait();
    if (trial && (trial.skin !== state.settings.skin || trial.rev !== state.skinRev)) beginTrial();
    const el = $('activeSkinLabel');
    if (el) el.textContent = `${state.settings.skin} · v${state.version}`;
    const heroCvs = $('heroThumb');
    if (heroCvs && state.skins.length > 0) {
      const idx = Math.max(0, state.skins.findIndex((s) => s.name === state.settings.skin));
      loadThumbInto(heroCvs, idx);
    }
  }

  function resetAllToDefault() {
    if (!confirm('要将所有桌面参数恢复为默认值吗？（保留快捷键、当前角色与角色库文件）')) return;
    const {skin,hotkeys} = state.settings;
    state.settings = structuredClone(state.defaults);
    Object.assign(state.settings,{skin,hotkeys});
    scheduleSave(true);
    renderCurrentPage();
    toast('已恢复默认设置');
  }

  // --- Page 1: General & Characters ---
  function updateAppearance(container = document) {
    const root = container instanceof HTMLElement ? container : document;
    const canvas = root.querySelector('#appearanceCat');
    if (!canvas) return;
    const s = state.settings;
    const shortEdge = Math.min(screen.width, screen.height) || 1080;
    const factor = s.auto_size ? shortEdge / 1080 : 1;
    const size = clampVal(Math.round(s.size_points * factor), 48, 256);
    canvas.style.width = canvas.style.height = `${size}px`;
    canvas.style.opacity = String(s.pet_opacity / 100);
    root.querySelector('#appearanceValue').textContent = s.pet_opacity
      ? `${size} 点 · ${s.pet_opacity}%` : '已隐藏';
  }
  window.addEventListener('resize', updateAppearance);
  window.screen.addEventListener?.('change', updateAppearance);

  const recommended = {
    follow: 'Control+Alt+Shift+KeyF', visible: 'Control+Alt+Shift+KeyH',
    previous: 'Control+Alt+Shift+ArrowLeft', next: 'Control+Alt+Shift+ArrowRight',
    add_toy: 'Control+Alt+Shift+ArrowUp', remove_toy: 'Control+Alt+Shift+ArrowDown',
    clear_toys: 'Control+Alt+Shift+KeyX',
    chalk: 'Control+Alt+Shift+KeyC', undo_chalk: 'Control+Alt+Shift+KeyZ', clear_chalk: 'Control+Alt+Shift+KeyE',
    settings: 'Control+Alt+Shift+KeyS', show: 'Control+Alt+Shift+KeyU', hide: 'Control+Alt+Shift+KeyI',
    roam: 'Control+Alt+Shift+KeyR', autoplay: 'Control+Alt+Shift+KeyP', fetch: 'Control+Alt+Shift+KeyG',
    drawing: 'Control+Alt+Shift+KeyM', ball: 'Control+Alt+Shift+KeyB', actions: 'Control+Alt+Shift+KeyA',
    push: 'Control+Alt+Shift+Digit1', hunt: 'Control+Alt+Shift+Digit2', tidy: 'Control+Alt+Shift+Digit3',
  };
  let recording = null;
  let recordTimeout;
  let failedKeys = [];

  function keyName(code) {
    const mac = state.platform === 'macos';
    const names = { Control: mac ? '⌃' : 'Ctrl', Alt: mac ? '⌥' : 'Alt', Shift: mac ? '⇧' : 'Shift',
      Meta: mac ? '⌘' : 'Win', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→', Space: '空格' };
    return names[code] || code.replace(/^(Key|Digit)/, '');
  }

  function finishRecording() {
    if (!recording) return;
    clearTimeout(recordTimeout);
    const { button, previous } = recording;
    recording = null;
    button.classList.remove('recording');
    button.replaceChildren(...previous);
    rpc('shortcut_recording', {active:false}).catch((e) => toast(e.message));
  }

  function beginRecording(action, button) {
    finishRecording();
    recording = {action, button, previous: Array.from(button.childNodes)};
    button.classList.add('recording');
    button.textContent = '请按组合键…';
    rpc('shortcut_recording', {active:true}).catch((e) => { finishRecording(); toast(e.message); });
    recordTimeout = setTimeout(finishRecording, 15000);
  }

  function updateKeys(keys) {
    finishRecording();
    state.settings.hotkeys = keys;
    failedKeys = [];
    scheduleSave(true);
    renderCurrentPage();
    setTimeout(syncDesktop, 420);
  }

  function usePresetKeys(onlyToys=false) {
    const keys = {...state.settings.hotkeys};
    const taken = new Set(Object.values(keys));
    let changed = false;
    for (const [name, combo] of Object.entries(recommended)) {
      if (onlyToys === true && !TOY_KEYS.some(([key])=>key===name)) continue;
      if (keys[name] || taken.has(combo)) continue;
      keys[name] = combo;
      changed = true;
    }
    if (changed) updateKeys(keys);
    toast(changed ? '已为未设置的操作填入推荐组合' : '推荐组合已设置或已被使用');
  }

  window.addEventListener('keydown', (e) => {
    if (!recording) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (e.repeat || /^(Control|Alt|Shift|Meta)(Left|Right)$/.test(e.code)) return;
    if (e.code === 'Escape') { finishRecording(); return; }
    const {action} = recording;
    const keys = {...state.settings.hotkeys};
    if (e.code === 'Backspace' || e.code === 'Delete') {
      delete keys[action];
      updateKeys(keys);
      return;
    }
    if (!(e.ctrlKey || e.altKey || e.metaKey)
      || !/^(Key[A-Z]|Digit[0-9]|Arrow(Left|Right|Up|Down)|Space|F([1-9]|1[0-2]))$/.test(e.code)) {
      toast('请按住 Ctrl、Alt 或系统键，再按字母、数字、方向键、空格或 F 键');
      return;
    }
    const combo = [e.ctrlKey && 'Control',e.altKey && 'Alt',e.shiftKey && 'Shift',e.metaKey && 'Meta',e.code]
      .filter(Boolean).join('+');
    if (state.platform === 'windows' && (combo === 'Control+Alt+Shift+KeyQ' || e.code === 'F12')) {
      toast('这组按键已保留，请换一组'); return;
    }
    if (Object.entries(keys).some(([name,value]) => name !== action && value === combo)) {
      toast('该组合已被其他操作使用，请换一组'); return;
    }
    keys[action] = combo;
    updateKeys(keys);
  }, true);
  window.addEventListener('blur', finishRecording);
  window.addEventListener('pagehide', finishRecording);
  document.addEventListener('pointerdown', (e) => {
    if (recording && !recording.button.contains(e.target)) finishRecording();
  },true);

  function shortcutRow(action, id, label, hint = '', skin = null) {
    const value = state.settings.hotkeys[action];
    const failed = value && failedKeys.includes(id);
    const record = h('button', {
      type:'button', class:'record-key', 'data-shortcut':action, 'aria-label': label + '快捷键',
      onClick: (e) => beginRecording(action, e.currentTarget),
    }, value ? value.split('+').map((code) => h('kbd', {}, keyName(code))) : '录入快捷键');
    const clear = h('button', {type:'button', class:'clear-key', title:'清除快捷键', 'aria-label': '清除' + label,
      disabled: !value, onClick: () => {
        const keys = {...state.settings.hotkeys};
        delete keys[action];
        updateKeys(keys);
      }}, '×');
    const icon = skin ? h('canvas', {class:'key-cat',width:160,height:160}) : null;
    const row = h('div', {class:'setting-row shortcut-row'},
      h('div',{class:'key-action'},icon,h('div',{class:'row-label'},
        h('span',{class:'row-title'},label),
        failed ? h('span',{class:'row-hint key-error'},'注册失败，可能已被系统或其他应用占用') :
          (hint && h('span',{class:'row-hint'},hint)))),
      h('div',{class:'key-controls'},record,clear));
    row.dataset.search = ('快捷键 ' + label + ' ' + hint).toLowerCase();
    if (icon && !state.search.trim()) loadThumbInto(icon, skin.index);
    return row;
  }

  function buildShortcutPage() {
    const follows = state.settings.follow_enabled;
    const visible = state.settings.pet_visible;
    const rows = [
      shortcutRow('visible',2,'隐藏 / 显示小猫',visible ? '当前显示，再按一次隐藏' : '当前隐藏，再按一次显示'),
      shortcutRow('show',8,'只显示小猫'),
      shortcutRow('hide',9,'只隐藏小猫'),
      shortcutRow('follow',1,'暂停 / 恢复跟随',follows ? '当前跟随鼠标' : '已暂停跟随'),
      shortcutRow('settings',10,'打开设置窗口'),
    ];
    const switches = [
      shortcutRow('drawing',14,'切换绘制方式','全局透明层绘制 / 鼠标绘制'),
      shortcutRow('ball',15,'切换原生鼠标 / 球形鼠标','使用当前的球体涂装'),
      shortcutRow('actions',16,'开关全部动作','保留每个动作的独立开关'),
    ];
    const play = [
      shortcutRow('roam',11,'开关自由活动'),
      shortcutRow('autoplay',12,'开关小猫自己玩'),
      shortcutRow('fetch',13,'开关抛球巡回'),
    ];
    const games = [
      shortcutRow('push',17,'开始推球'),
      shortcutRow('hunt',18,'开始捕猎练习'),
      shortcutRow('tidy',19,'整理玩具到角落'),
    ];
    const cycle = [
      shortcutRow('previous',3,'切换到上一只'),
      shortcutRow('next',4,'切换到下一只'),
    ];
    const cats = state.skins.map((skin) => shortcutRow('skin:' + skin.name,100 + skin.index,skin.name,
      skin.name === state.settings.skin ? '当前角色' : '',skin));
    const active = new Set([...Object.keys(recommended), ...state.skins.map((s) => 'skin:' + s.name)]);
    for (const id of Object.keys(state.settings.hotkeys)) {
      if (id.startsWith('skin:') && !active.has(id)) cats.push(shortcutRow(id, -1, id.slice(5), '角色已移除，可清除绑定'));
    }
    const clearAll = h('button', {type:'button', class:'link-btn', onClick: () => {
      if (confirm('清除全部快捷键？')) updateKeys({});
    }}, '全部清除');
    return [
      makeSection('全局操作', rows, state.platform === 'macos'
        ? '至少搭配 ⌃ Control、⌥ Option 或 ⌘ Command。录入时按删除键可清除。'
        : '至少搭配 Ctrl、Alt 或 Windows 键。录入时按退格键可清除。',clearAll),
      makeSection('鼠标与动作', switches),
      makeSection('粉笔围栏', chalkShortcuts(), '画线时左键拖动，Esc 或右键收起粉笔。暂停跟随后，小猫会避开白线。'),
      makeSection('自主活动', play, '暂停跟随后生效。'),
      toyShortcutSection('桌面玩具','添加时自动打开桌面玩具，最多 24 个。减少到零或清空后仍保留球款和鼠标外观。'),
      makeSection('发起玩球', games, '暂停跟随并显示小猫，打开桌面玩具、小猫自己玩和对应玩法后可用。'),
      makeSection('切换角色', cycle),
      makeSection('直接切换角色',cats,'按角色名称保存，新增的小猫也会出现在这里。'),
    ].filter(Boolean);
  }

  async function syncDesktop() {
    if (!state.settings || recording || pendingSave) return;
    const rev = saveRevision;
    try {
      await saveQueue;
      const {failed, ...live} = await rpc('desktop_state');
      if (rev !== saveRevision || recording || pendingSave) return;
      const changed = Object.keys(live).some((k) => JSON.stringify(live[k]) !== JSON.stringify(state.settings[k]));
      const changedStatus = failed.join(',') !== failedKeys.join(',');
      if (!changed && !changedStatus) return;
      failedKeys = failed;
      Object.assign(state.settings,live);
      if (changed) {
        const previousTrial = trial;
        updateSidebarHeader();
        if (trial && previousTrial === trial) beginTrial();
      }
      if (['shortcuts','toys'].includes(state.page) || (changed && (!widePages.includes(state.page) || state.search.trim()))) {
        renderCurrentPage();
      }
    } catch (e) { toast(e.message); }
  }
  window.addEventListener('miaostep-controls', syncDesktop);
  const screenPermissionHint='macOS 尚未允许当前版本录屏。如果开关已打开，先退出并重开喵步。仍无效时，在系统设置中移除旧条目，再添加当前应用。';
  async function refreshScreenStatus() {
    const el=document.getElementById('screen-status');
    if (!el || document.hidden || !state.settings) return;
    const reveal=el.closest('.section-block')?.querySelector('.reveal-app');
    const s=state.settings;
    if (!s.screen_gaze || !s.gaze_enabled || !s.actions_enabled || !s.pet_visible || s.follow_enabled) {
      if(reveal) reveal.hidden=true;
      el.textContent = s.follow_enabled ? '暂停跟随后可以观察画面'
        : !s.pet_visible ? '先显示小猫，才能观察画面'
        : !s.actions_enabled ? '请在「动作开关」开启桌面动作'
        : !s.gaze_enabled ? '请在「动作开关」开启目光追踪'
        : '画面观察已关闭';
      return;
    }
    try {
      const status=await rpc('screen_status');
      if(reveal) reveal.hidden=status!=='permission';
      el.textContent = ({
        permission:screenPermissionHint,
        unavailable:state.platform==='macos'?'已获录屏权限，暂时读不到画面，正在重试。':'屏幕不可用，停稳后看球或鼠标。',
        starting:'正在读取画面变化',
        observing:'正在观察，等待画面变化',
        tracking:'正在追踪' + (s.focus_nearest ? '离猫最近的区域' : '变化最大的区域'),
      })[status] || '等待小猫清醒、空闲并停稳';
    } catch { el.textContent='暂时无法获取观察状态'; }
  }
  setInterval(refreshScreenStatus, 900);
  window.addEventListener('focus', () => { updateAppearance(); syncDesktop(); refreshScreenStatus(); });
  setInterval(() => {
    if (!document.hidden && document.hasFocus() && state.platform === 'windows') syncDesktop();
  }, 1200);

  function buildGeneralPage() {
    const out = [];
    if (!state.search.trim()) {
      const activeIdx = Math.max(0, state.skins.findIndex((s) => s.name === state.settings.skin));
      const activeMeta = state.skins[activeIdx] || null;
      const heroCanvas = h('canvas', { id: 'heroThumb', width: 160, height: 160 });
      if (state.skins.length > 0) loadThumbInto(heroCanvas, activeIdx);

      const styleLabels = {
        black: '小黑喵骨架',
        columbia: '哥伦比亚长发骨架',
        sesame: '芝麻酥圆润骨架',
        classic: '通用经典骨架',
      };
      const summaryParts = [];
      if (activeMeta) {
        summaryParts.push(styleLabels[activeMeta.style] || '自定义骨架');
        if (activeMeta.paint_layers > 0) summaryParts.push(`手绘涂装 ${activeMeta.paint_layers} 层`);
        if (activeMeta.parts > 0) summaryParts.push(`立体配饰 ${activeMeta.parts}`);
      }
      summaryParts.push(`最高 ${state.settings.fps} 帧/秒`);

      out.push(
        h(
          'section',
          { class: 'hero-profile' },
          h('div', { class: 'hero-avatar-ring' }, heroCanvas),
          h('h1', { class: 'hero-name' }, state.settings.skin),
          h('p', { class: 'hero-lead' }, summaryParts.join(' · ')),
          h(
            'div',
            { class: 'hero-actions' },
            h('button', {
              type: 'button',
              class: 'btn btn-ink',
              onClick: async () => {
                state.workshop = await rpc('workshop_load', { index: activeIdx });
                switchPage('workshop');
              },
            }, iconSvg('brush'), '进入 3D 涂装'),
            h('button', {
              type: 'button',
              class: 'btn btn-quiet',
              onClick: async () => {
                state.workshop = await rpc('workshop_load', { blank: true });
                switchPage('workshop');
              },
            }, iconSvg('plus'), '新建角色'),
            h('button', {
              type: 'button',
              class: 'btn btn-quiet',
              onClick: () => $('fileImportCat').click(),
            }, '导入 JSON'),
            h('button', {
              type: 'button',
              class: 'btn btn-quiet',
              onClick: resetAllToDefault,
            }, '恢复默认参数')
          )
        )
      );

      const grid = h('div', { class: 'skin-grid' });
      state.skins.forEach((sk) => {
        const cvs = h('canvas', { width: 160, height: 160 });
        loadThumbInto(cvs, sk.index);
        const badges = [];
        if (sk.paint_layers > 0) badges.push(`涂装 ${sk.paint_layers} 层`);
        if (sk.parts > 0) badges.push(`配饰 ${sk.parts}`);
        if (!badges.length) badges.push(sk.bundled ? '内置造型' : '自定义造型');

        const card = h(
          'div',
          {
            class: 'skin-card' + (state.settings.skin === sk.name ? ' selected' : ''),
            role:'button',tabindex:0,'aria-label':'切换到'+sk.name,
            onKeyDown:e=>{if(e.target===e.currentTarget && (e.key==='Enter'||e.key===' ')){e.preventDefault();selectSkin(sk.index);}},
            onClick:()=>selectSkin(sk.index),
          },
          h('div', { class: 'skin-avatar-circle' }, cvs),
          h('div', { class: 'skin-name', title: sk.name }, sk.name),
          h('div', { class: 'skin-tags' }, badges.join(' · ')),
          h(
            'div',
            { class: 'skin-card-actions' },
            h('button', {
              type: 'button',
              class: 'btn btn-quiet',
              onClick: async (e) => {
                e.stopPropagation();
                try {
                  state.workshop = await rpc('workshop_load', { index: sk.index });
                  switchPage('workshop');
                } catch (err) { toast(err.message); }
              },
            }, '涂装'),
            h('button', {
              type: 'button',
              class: 'btn btn-quiet',
              title: '复制一份新角色',
              onClick: async (e) => {
                e.stopPropagation();
                try {
                  const res = await rpc('skin_duplicate', { index: sk.index });
                  state.skins = res.skins;
                  state.skinRev = res.skin_rev;
                  state.workshop = res.workshop;
                  toast('已创建副本并载入工坊');
                  switchPage('workshop');
                } catch (err) { toast(err.message); }
              },
            }, '复制'),
            h('button', {
              type: 'button',
              class: 'btn btn-quiet btn-danger',
              title: sk.bundled ? '恢复该内置角色原貌' : '删除该角色文件',
              onClick: async (e) => {
                e.stopPropagation();
                const msg = sk.bundled
                  ? `要将内置角色「${sk.name}」恢复为出厂原貌吗？`
                  : `确定要删除自定义角色「${sk.name}」吗？`;
                if (!confirm(msg)) return;
                try {
                  const res = await rpc('skin_delete', { index: sk.index });
                  state.skins = res.skins;
                  state.skinRev = res.skin_rev;
                  state.settings = res.settings;
                  updateSidebarHeader();
                  renderCurrentPage();
                  toast(sk.bundled ? '已恢复出厂造型' : '已删除角色');
                } catch (err) { toast(err.message); }
              },
            }, sk.bundled ? '还原' : '删除')
          )
        );
        grid.append(card);
      });

      const reloadBtn = h('button', {
        type: 'button',
        class: 'link-btn',
        onClick: async () => {
          const res = await rpc('skins_reload');
          state.skins = res.skins;
          state.skinRev = res.skin_rev;
          state.settings = res.settings;
          updateSidebarHeader();
          renderCurrentPage();
          toast(`已刷新 ${state.skins.length} 个角色`);
        },
      }, '刷新角色列表');

      out.push(
        h(
          'div',
          { class: 'section-block' },
          h('div', { class: 'section-title' }, h('span', {}, `角色库（${state.skins.length} / 64）`), reloadBtn),
          grid
        )
      );
    }

    const desktop = makeSection('桌面控制', desktopToggles());
    if (desktop) out.push(desktop);
    const appearanceRows = [
      toggleRow('auto_size', '随屏幕自动缩放', '以屏幕短边 1080 点为基准，跨屏时平滑过渡', updateAppearance),
      sliderRow('size_points', '角色大小', 48, 256, 1, '点', {
        integer: true, hint: '可输入 48–256 点，自动缩放时调节基准大小', onCommit: updateAppearance,
      }),
      sliderRow('pet_opacity', '整体不透明度', 0, 100, 1, '%', {
        integer: true, hint: '同时调整阴影和特效的透明度，0% 隐藏猫咪', onCommit: updateAppearance,
      }),
      sliderRow('shadow_strength', '落地投影浓度', 0, 1.5, 0.05, '倍', { hint: '身体、四爪与尾巴向桌面投射柔和阴影，0 为关闭' }),
    ];
    if (!state.search.trim()) {
      const idx = Math.max(0, state.skins.findIndex((s) => s.name === state.settings.skin));
      const canvas = h('canvas', { id: 'appearanceCat', width: 384, height: 384, 'aria-label': '角色大小和不透明度预览' });
      const preview = h('div', { class: 'appearance-preview' },
        canvas, h('span', { class: 'appearance-label' }, '本屏预览'), h('output', { id: 'appearanceValue' }));
      appearanceRows.unshift(preview);
      updateAppearance(preview);
      fetchRgba(`/api/skin/thumb?index=${idx}&appearance=1&rev=${state.skinRev}`)
        .then((buf) => paintRgbaCanvas(canvas, buf, 384))
        .catch(() => { preview.hidden = true; });
    }
    appearanceRows.push(h('div',{class:'setting-row','data-search':'全局透明层绘制 鼠标绘制 毛线球 指针 碰撞'},
      h('span',{class:'row-title'},'鼠标与指针'),
      h('button',{class:'link-btn',type:'button',onClick:()=>document.querySelector('[data-page="pointer"]').click()},'指针设置与涂装 ›')));
    const lighting = h('button',{type:'button',class:'link-btn',onClick:()=>switchPage('lighting')},'环境光 ›');
    out.push(makeSection('外观与显示', appearanceRows, '',lighting));

    out.push(
      makeSection(
        '系统与性能帧率',
        [
          toggleRow('auto_pause', '全屏游戏或演示时自动暂停', '降低全屏独占应用下的处理器与显卡唤醒'),
          sliderRow('fps', '活动最高帧率', 30, 144, 1, '帧/秒', { integer: true }),
          sliderRow('transition_fps', '待机过渡帧率', 30, 144, 1, '帧/秒', { integer: true, hint: '用于回正、坐下、伸懒腰、气泡等过渡阶段' }),
          sliderRow('idle_fps', '静止待机帧率', 20, 144, 1, '帧/秒', { integer: true }),
          sliderRow('sleep_fps', '熟睡节能帧率', 12, 144, 1, '帧/秒', { integer: true }),
        ],
        '静止后自动分级降频；各档均不超过当前显示器物理刷新率。'
      )
    );
    return out.filter(Boolean);
  }

  // --- Page 2: Follow, Idle & Scroll ---
  const ACTION_GROUPS = [
    ['常用动作', [
      ['portal', '黑洞穿梭', '远距离穿梭，支持滚进滚出'],
      ['dash', '跳跃飞扑', '快速远移时先跑，最后一步扑向落点'],
      ['strike_enabled', '拍击', '统一控制单爪与双爪拍击'],
      ['scroll', '滚轮翻滚', '连续滚动只在结束时落地'],
      ['hold', '长按保持', '双爪前伸，后腿让位'],
      ['sleep', '睡觉', '静止一段时间后入睡'],
    ]],
    ['移动与转向', [
      ['walk', '走路'], ['run', '奔跑'], ['backstep', '后退'],
      ['stop_bounce', '急停回弹'], ['reposition', '停步后回正'],
      ['gaze_enabled', '目光追踪', '跟随时看鼠标，暂停后优先看手里的球。画面变化可在「跟随与转向」中设置'], ['edge', '边缘转向'], ['edge_line', '顶边引导线'],
    ]],
    ['拍击与拖动', [
      ['left_click', '左键拍击'], ['right_click', '右键拍击'],
      ['middle_click', '中键双爪拍击'], ['chord', '左右键合击'],
      ['impact_fx', '拍击特效'],
      ['drag', '按住拖动'], ['text', '文本划词'],
    ]],
    ['休息与唤醒', [
      ['sit', '坐下'], ['stretch', '伸懒腰'], ['lie', '趴下'],
      ['sleep_fx', '睡眠 Zzz'], ['wake', '轻推唤醒'], ['quick_nap', '快速再睡'],
      ['signature', '卷尾与抱碗'], ['columbia_sit', '哥伦比亚喵闭眼坐姿'],
    ]],
    ['待机细节', [
      ['breathing', '呼吸起伏'], ['blink_fx', '眨眼'], ['ear_fx', '耳朵轻抖'],
      ['idle_fx', '待机小动作'], ['idle_rock', '身体轻摇'], ['idle_tail', '摆尾'],
      ['groom', '洗脸'], ['doze', '打盹'],
    ]],
    ['其他反应', [
      ['soft_shake', '轻摇呼噜转身'], ['hard_shake', '重摇眩晕摔倒'],
      ['loading', '忙碌时摆头并显示转轮'], ['volume', '音量变化时喵叫'],
      ['resize_pose', '窗口缩放时伸爪'], ['forbidden_pose', '禁止操作时收爪'],
    ]],
  ];

  function buildActionsPage() {
    const master = toggleRow('actions_enabled', '启用桌面动作', '关闭后小猫保持站姿，保留下面的开关设置。', () => { if (state.search) renderCurrentPage(); else refresh(); });
    const sources = new Map();
    const groups = ACTION_GROUPS.map(([name, items]) => {
      const rows = items.map(([key, title, hint]) => {
        const row = toggleRow(key, title, hint, () => {
          if (['sit', 'stretch', 'lie', 'sleep'].includes(key)) {
            state.settings.custom_rest_schedule = true;
            reorderRestSchedule(key + '_after');
          }
          refresh();
        });
        sources.set(key, row);
        return row;
      });
      const jump = name === '常用动作' && !state.search.trim()
        ? h('button', { type: 'button', class: 'link-btn', onClick: () => switchPage('motion') }, '调节动作参数') : null;
      const block = makeSection(name, rows, '', jump);
      block?.classList.add('action-grid');
      return block;
    });
    const parent = {
      left_click: 'strike_enabled', right_click: 'strike_enabled',
      middle_click: 'strike_enabled', chord: 'strike_enabled', impact_fx: 'strike_enabled',
      sleep_fx: 'sleep', quick_nap: 'sleep', signature: 'sit', columbia_sit: 'sit',
      groom: 'idle_fx', doze: 'idle_fx', idle_rock: 'idle_fx', idle_tail: 'idle_fx',
      edge_line: 'edge',
    };
    function refresh() {
      for (const [key, row] of sources) {
        const disabled = !state.settings.actions_enabled || (parent[key] && !state.settings[parent[key]]);
        row.classList.toggle('action-muted', Boolean(disabled));
        row.querySelector('input').disabled = Boolean(disabled);
      }
    }
    refresh();
    return [makeSection('', [master]), ...groups].filter(Boolean);
  }

  function actionParameters(name, key, hint, rows, after) {
    const refresh = () => {
      const disabled = !state.settings[key] || !state.settings.actions_enabled;
      for (const row of rows) {
        row.querySelectorAll('input,button').forEach((el) => { el.disabled = disabled; });
      }
      if (after) after();
    };
    const toggle = toggleRow(key, '启用' + name, hint, refresh);
    toggle.querySelector('input').disabled = !state.settings.actions_enabled;
    refresh();
    return makeSection(name, [toggle, ...rows]);
  }

  function buildGaitSettings(flight = false) {
    // Mirror the enabled thresholds in Settings::validated without
    // rebuilding the page or interrupting an active slider drag.
    const gates = new Map();
    function refresh() {
      const s = state.settings;
      if (s.walk && s.run) s.run_speed = Math.max(s.run_speed, s.walk_speed + 1);
      if (s.run && s.dash) s.dash_trigger = Math.max(s.dash_trigger, s.run_speed + 1);
      for (const [key, row] of gates) {
        row.querySelector('input[type=range]').value = String(s[key]);
        const box = row.querySelector('.num-box');
        if (box !== document.activeElement) box.value = formatNum(s[key]);
      }
    }
    function gate(key, toggleKey, title, min, max, step) {
      const row = sliderRow(key, title, min, max, step, '单位/秒', {
        toggleKey, onCommit: refresh, onToggle: refresh,
      });
      gates.set(key, row);
      return row;
    }
    if (flight) {
      return actionParameters('跳跃飞扑', 'dash', '起跳后锁定落点，落点有点击时在下降途中挥爪', [
        gate('dash_trigger', null, '飞扑触发速度', 120, 8000, 10),
        sliderRow('dash_min', '触发飞扑的最短距离', 240, 1200, 10, '单位', { hint: '快速移动鼠标，一次移够这段距离才会扑' }),
        sliderRow('dash_stride', '最后一跃的距离', 100, 640, 10, '单位', { hint: '调大可提前起跳，调小会多跑几步' }),
        sliderRow('dash_speed', '空中飞扑速度', 0.75, 1.5, 0.05, '倍'),
        sliderRow('dash_brake', '落地缓冲时间', 0.12, 0.5, 0.01, '秒', { hint: '前爪着地后收腿，转向新位置再起跳' }),
      ], refresh);
    }
    const walking = [
      gate('walk_speed', 'walk', '开始走路的速度', 3, 100, 1),
      gate('run_speed', 'run', '开始跑步的速度', 60, 600, 1),
    ];
    refresh();
    return makeSection('走路与跑步', walking);
  }

  function desktopToggles() {
    return [
      toggleRow('follow_enabled', '跟随鼠标', '关闭后可以自由活动，也可以留在原地观察。'),
      toggleRow('pet_visible', '显示小猫', '隐藏后可通过快捷键或菜单重新显示'),
    ];
  }

  function screenAccessButton() {
    if(state.platform!=='macos') return null;
    const reveal=h('button',{
      type:'button',class:'link-btn reveal-app',hidden:true,
      onClick:async()=>{
        try { await rpc('show_current_app'); } catch(e) { toast(e.message); }
      },
    },'定位当前应用');
    const permission=h('button', {
      type: 'button', class: 'btn btn-quiet btn-sm',
      onClick: async () => {
        try {
          const allowed = await rpc('screen_access');
          reveal.hidden=allowed;
          toast(allowed ? '当前版本已获录屏权限' : '请在系统设置中允许当前版本录屏，再重新打开喵步。');
          refreshScreenStatus();
        } catch (e) { toast(e.message); }
      },
    }, '屏幕录制权限');
    return h('div',{class:'screen-access'},reveal,permission);
  }

  // The lighting sample uses the same model and ball shaders as the desktop.
  // Coalesce drag changes, never run an animation loop on other settings pages.
  function buildLightingPage() {
    const enabled = toggleRow('ambient_enabled', '启用环境光',
      '小猫、球形鼠标、桌面玩具和动作特效一起受光。', renderCurrentPage);
    const source = segmentedRow('ambient_auto', '光色来源',
      [['跟随屏幕', true], ['固定光色', false]],
      '屏幕像一块发光的地板。小猫和球分别从脚下取色，趴下时下巴更亮，跳起时反光减弱。', renderCurrentPage);
    const power = sliderRow('ambient_strength', '环境光强度', 0, 100, 1, '%',
      {integer:true, onCommit:() => draw()});
    const automatic = state.settings.ambient_auto;
    const colors = [
      ['暖阳','#ffc386'],['玫瑰','#ff88a0'],['薰衣草','#b097ff'],
      ['冰蓝','#73baff'],['薄荷','#69e3c3'],['月白','#e3edff'],
    ];
    const picker = h('input',{type:'color',value:state.settings.ambient_color,
      'aria-label':'自定义光色',title:'自定义光色'});
    const colorValue = h('output',{class:'light-hex'});
    const palette = h('div',{class:'light-palette',role:'group','aria-label':'选择光色'});
    function syncChips() {
      const hex=state.settings.ambient_color;
      picker.value=hex;
      colorValue.textContent=hex.toUpperCase();
      for (const chip of palette.querySelectorAll('button')) {
        chip.setAttribute('aria-pressed',String(chip.dataset.hex===hex.toLowerCase()));
      }
    }
    function choose(hex, commit) {
      state.settings.ambient_color=hex;
      syncChips();
      draw();
      scheduleSave(commit);
    }
    for (const [name,hex] of colors) {
      palette.append(h('button',{type:'button',class:'light-chip',title:name,
        'aria-label':name,'data-hex':hex,style:'--chip:'+hex,onClick:()=>choose(hex,true)}));
    }
    picker.addEventListener('input',()=>choose(picker.value,false));
    picker.addEventListener('change',()=>choose(picker.value,true));
    palette.append(h('label',{class:'light-custom'},picker,colorValue));
    syncChips();
    const tint=h('div',{class:'setting-row light-row','data-search':'环境光 光色 暖阳 冷色 暖色 自定义 备用 固定 打光'},
      h('div',{class:'row-label'}, h('span',{class:'row-title'},automatic?'备用光色':'固定光色'),
        h('span',{class:'row-hint'},automatic?'屏幕不可用时自动使用这个颜色。':'选择预设或点色块自定义。')),palette);
    const rows=[enabled,source,power,tint];
    for (const row of rows) row.dataset.search+=' 环境色打光 环境光 光照';
    const settings = makeSection('光照设置',rows);
    if (state.search.trim()) return [settings].filter(Boolean);

    const canvas=h('canvas',{width:800,height:200,'aria-label':'当前角色、毛线球、网球、足球和星扣球的光照预览'});
    const badge=h('span',{class:'light-badge'});
    const compare=h('button',{class:'light-compare',type:'button','aria-pressed':'false',
      onClick:()=>{original=!original;draw();}},'对比原色');
    const preview=h('div',{class:'light-preview'},canvas,badge,compare);
    const note=h('span',{class:'row-hint'});
    const permission=automatic && state.platform==='macos' ? screenAccessButton() : null;
    const info=h('div',{class:'light-info'},
      h('div',{class:'row-label'},h('strong',{},automatic?'屏幕取色':'固定光色'),note),permission);
    let original=false, busy=false, pending=false, previous='', status='';
    async function draw() {
      if (state.search || !canvas.isConnected || trial) return;
      if (busy) { pending=true;return; }
      busy=true;
      const s=state.settings;
      const live=s.ambient_enabled && automatic && s.ambient_strength>0;
      try {
        const reading = live ? await rpc('lighting_status') : null;
        status = reading?.phase ?? reading;
        if(!canvas.isConnected) return;
        if(permission) permission.querySelector('.reveal-app').hidden=status!=='permission' || !s.pet_visible;
        const sampled=live && status==='active';
        const usingColor=!original && s.ambient_strength>0;
        preview.style.setProperty('--light-color',sampled?'#c2cbe3':s.ambient_color);
        preview.style.setProperty('--light-gain',usingColor ? String(s.ambient_strength/100) : '0');
        compare.textContent=original?'查看光照':'对比原色';
        compare.setAttribute('aria-pressed',String(original));
        badge.textContent=!usingColor?'原色':!s.ambient_enabled?'仅预览':sampled?'实时取色':automatic?'备用光色':'固定光色';
        const why=!s.ambient_enabled?'当前只在这里预览。':!s.ambient_strength?'强度为零，当前显示原色。':
          !s.pet_visible?'小猫已隐藏，屏幕取色暂停。':sampled?'正在按位置取色，同一显示器共享采样。':
          status==='permission'?'暂用备用光色。'+screenPermissionHint:
          status==='unavailable'?(state.platform==='macos'?'已获录屏权限，暂时读不到画面，正在重试。':'屏幕暂不可用，正在使用备用光色。'):'等待桌面取色，暂用备用光色。';
        note.textContent=automatic
          ? why+'开启后在本机低分辨率取色，不保存、不上传画面。'
          : '从地面用同一种光色照亮小猫和球，无需为打光读取屏幕。';
        const query=new URLSearchParams({index:activeSkinIndex(),color:s.ambient_color.slice(1),
          power:original?0:s.ambient_strength,live:sampled?1:0,rev:state.skinRev});
        if (sampled && !original) query.set('light', reading.revision);
        if (previous===String(query)) return;
        const data=await fetchRgba('/api/lighting?'+query);
        if(canvas.isConnected && !pending) {
          canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(data),800,200),0,0);
          previous=String(query);
        }
      } catch {
        if(canvas.isConnected) badge.textContent='预览暂不可用';
      } finally {
        busy=false;
        if(pending) {pending=false;requestAnimationFrame(draw);}
      }
    }
    // Pause while closed, off-screen, or unchanged in fixed-light mode.
    const refresh=()=>{
      if(!canvas.isConnected) return;
      if (!document.hidden && !trial) draw();
      if (!previous || (automatic && state.settings.ambient_enabled)) setTimeout(refresh,850);
    };
    setTimeout(refresh,0);
    return [preview,settings,info];
  }

  // Each selection replaces only the parts of the desktop that it touches.
  // Other screens retain their own bounds, including disconnected screens.
  let pickingFence = false, fenceScreens = null, currentScreen = null;
  let loadingScreens = false;

  function sameScreen(a,b) {
    if (!a || !b) return false;
    return a.id && b.id ? a.id===b.id : a.screen[0]===b.screen[0] && a.screen[1]===b.screen[1];
  }

  async function refreshFenceScreens() {
    if (loadingScreens || state.page!=='fence') return;
    loadingScreens=true;
    try {
      const screens=await rpc('fence_screens');
      if (JSON.stringify(screens)===JSON.stringify(fenceScreens)) return;
      fenceScreens=screens;
      if (state.page==='fence' && !state.search.trim()) renderCurrentPage();
    } catch (_) {
      // Saved bounds are still editable if the host is changing displays.
      fenceScreens=[];
    } finally { loadingScreens=false; }
  }
  window.addEventListener('focus',refreshFenceScreens);
  window.addEventListener('miaostep-controls',refreshFenceScreens);

  function saveZones(zones, enabled) {
    state.settings.activity_fence=zones;
    state.settings.fence_enabled=!!zones.length && enabled;
    scheduleSave(true);
    renderCurrentPage();
  }

  function applyZones(parts) {
    const keep=state.settings.activity_fence.filter(old=>!parts.some(p=>sameScreen(p,old)));
    currentScreen=parts[0];
    saveZones([...keep,...parts],true);
  }

  async function pickFence() {
    if (pickingFence) return;
    pickingFence=true;
    try {
      document.activeElement?.blur();
      if (pendingSave) scheduleSave(true);
      await saveQueue;
      let result=await rpc('pick_fence');
      while (result?.pending) {
        await new Promise(resolve=>setTimeout(resolve,140));
        result=await rpc('poll_fence');
      }
      if (!result?.length) return;
      applyZones(result);
      await refreshFenceScreens();
    } catch (e) { toast(e.message); }
    finally { pickingFence=false; }
  }

  // Match by local display number and reproject from the original dimensions.
  // Opening the page never changes the saved geometry.
  function zoneFor(screen) {
    const saved=state.settings.activity_fence.find(a=>sameScreen(a,screen));
    if (!saved) return null;
    const [,,w,h]=screen.screen;
    const sx=w/saved.screen[2], sy=h/saved.screen[3];
    const [x,y,rw,rh]=saved.area;
    const width=clampVal(Math.round(rw*sx),96,w), height=clampVal(Math.round(rh*sy),96,h);
    return {...screen,area:[Math.min(Math.round(x*sx),w-width),Math.min(Math.round(y*sy),h-height),width,height]};
  }

  function fenceDiagram(screens) {
    const zones=state.settings.activity_fence;
    const selected=screens.find(a=>sameScreen(a,currentScreen)) || screens.find(a=>zoneFor(a)) || screens[0];
    currentScreen=selected;
    const unit=state.platform==='macos'?'点':'像素';
    const left=Math.min(...screens.map(a=>a.screen[0])), top=Math.min(...screens.map(a=>a.screen[1]));
    const width=Math.max(...screens.map(a=>a.screen[0]+a.screen[2]))-left;
    const height=Math.max(...screens.map(a=>a.screen[1]+a.screen[3]))-top;
    const stage=h('div',{class:'fence-map',style:'aspect-ratio:'+width+'/'+height+';max-width:'+(198*width/height)+'px'});
    const select=screen=>{currentScreen=screen;renderCurrentPage();};
    let editor=null;
    screens.forEach((screen,i)=>{
      const [x,y,w,ht]=screen.screen;
      const current=screen===selected;
      const zone=zoneFor(screen);
      const tile=h('div',{class:'fence-screen'+(current?' chosen':''),
        onClick:()=>{if(!current) select(screen);} });
      Object.assign(tile.style,{left:100*(x-left)/width+'%',top:100*(y-top)/height+'%',
        width:100*w/width+'%',height:100*ht/height+'%'});
      stage.append(tile);
      if(zone) {
        const cat=h('canvas',{width:160,height:160,'aria-hidden':'true'});
        if(current) loadThumbInto(cat,activeSkinIndex());
        const handle=current?h('span',{class:'fence-handle','aria-hidden':'true'}):null;
        const box=h('div',{class:'fence-area'},current?cat:null,handle);
        tile.append(box);
        const bounds=()=>zone.area;
        function display() {
          const [x,y,rw,rh]=bounds();
          Object.assign(box.style,{left:x/w*100+'%',top:y/ht*100+'%',width:rw/w*100+'%',height:rh/ht*100+'%'});
        }
        display();
        if(current) {
          const fields=['左边距','上边距','宽度','高度'].map(label=>
            h('input',{class:'num-box',type:'number',step:1,'aria-label':'围栏'+label}));
          editor=h('div',{class:'fence-values'},fields.map(field=>
            h('label',{},field.getAttribute('aria-label').slice(2),field,h('span',{},unit))));
          const sync=()=>{
            display();
            const [x,y,rw,rh]=bounds();
            const limits=[w-rw,ht-rh,w-x,ht-y];
            fields.forEach((field,i)=>{
              field.min=i<2?0:96;
              field.max=limits[i];
              field.value=bounds()[i];
            });
          };
          const save=()=>{
            state.settings.activity_fence=state.settings.activity_fence.map(old=>sameScreen(old,zone)?zone:old);
            scheduleSave(true);
          };
          fields.forEach((field,i)=>field.addEventListener('change',()=>{
            if(Number.isFinite(field.valueAsNumber)) {
              bounds()[i]=clampVal(Math.round(field.valueAsNumber),Number(field.min),Number(field.max));
              save();
            }
            sync();
          }));
          let drag=null;
          box.addEventListener('pointerdown',event=>{
            if(event.button!==0 || drag) return;
            event.preventDefault();
            box.setPointerCapture(event.pointerId);
            drag={id:event.pointerId,x:event.clientX,y:event.clientY,resize:event.target===handle,rect:[...bounds()]};
          });
          box.addEventListener('pointermove',event=>{
            if(!drag || event.pointerId!==drag.id) return;
            const [x,y,rw,rh]=drag.rect, r=tile.getBoundingClientRect();
            const dx=Math.round((event.clientX-drag.x)*w/r.width);
            const dy=Math.round((event.clientY-drag.y)*ht/r.height);
            zone.area=drag.resize
              ? [x,y,clampVal(rw+dx,96,w-x),clampVal(rh+dy,96,ht-y)]
              : [clampVal(x+dx,0,w-rw),clampVal(y+dy,0,ht-rh),rw,rh];
            sync();
          });
          box.addEventListener('lostpointercapture',event=>{
            if(drag && drag.id===event.pointerId){drag=null;save();}
          });
          sync();
        }
      }
      if(screens.length>1) tile.append(h('span',{class:'fence-index'},i+1));
    });
    const tabs=h('div',{class:'fence-tabs'},screens.map((s,i)=>
      h('button',{type:'button',class:'fence-tab','aria-pressed':s===selected?'true':'false',
        onClick:()=>select(s)},'屏幕 '+(i+1))));
    const [,,w,ht]=selected.screen;
    const whole=h('button',{type:'button',class:'link-btn fence-whole',
      onClick:()=>applyZones([{...selected,area:[0,0,w,ht]}])},'使用整屏');
    const remove=editor?h('button',{type:'button',class:'link-btn fence-remove',onClick:()=>
      saveZones(state.settings.activity_fence.filter(a=>!sameScreen(a,selected)),state.settings.fence_enabled)},'移除此屏'):null;
    const offline=zones.filter(a=>!screens.some(b=>sameScreen(a,b)));
    const status=offline.length===0?'':offline.length===zones.length
      ? '已划定的屏幕未连接，暂时在当前屏幕按比例使用第一个范围。'
      : offline.length+' 块屏幕未连接，已保留原范围。';
    return h('div',{class:'fence-diagram'},
      h('div',{class:'fence-stage'},stage),
      h('div',{class:'fence-desc'},tabs,h('span',{},w+' × '+ht+' '+unit),h('div',{class:'fence-actions'},whole,remove)),
      editor, status?h('div',{class:'fence-desc'},status):null);
  }

  function chalkShortcuts() {
    return [
      shortcutRow('chalk',20,'拿起 / 收起粉笔'),
      shortcutRow('undo_chalk',21,'撤销上一笔'),
      shortcutRow('clear_chalk',22,'清空粉笔线'),
    ];
  }

  function chalkSection() {
    const use = async cmd => {
      if (cmd === 'chalk_clear' && !confirm('清除全部粉笔线？已划定的矩形围栏会保留。')) return;
      try {
        await saveQueue;
        await rpc(cmd);
        if (cmd === 'chalk_toggle') toast('按住左键画线，Esc 或右键退出');
      } catch (e) { toast(e.message); }
    };
    const button = (cmd, label, primary=false) => h('button', {
      type:'button', class:primary?'btn btn-ink':'btn btn-quiet', onClick:()=>use(cmd)
    },label);
    const row=h('div',{class:'setting-row fence-tools','data-search':'粉笔 白线 画线 避让 闭合 围栏'},
      h('div',{class:'row-label'},h('span',{class:'row-title'},'在桌面画白线'),
        h('span',{class:'row-hint'},'按住左键画线，松开可另起一笔。Esc 或右键收起粉笔。')),
      h('div',{class:'fence-actions'},button('chalk_undo','撤销'),button('chalk_clear','清空'),button('chalk_toggle','拿起粉笔',true)));
    return makeSection('粉笔围栏',[row,...chalkShortcuts()],
      '暂停跟随后，小猫能绕过线头，不能穿过白线。画圈后可以提起小猫放到另一侧。球可滚过白线，停在线边时小猫可以伸爪捞回。跟随时不受限，退出喵步会清空白线。');
  }

  function buildFencePage() {
    const s=state.settings;
    const zones=s.activity_fence, has=zones.length>0;
    if(fenceScreens===null && state.page==='fence') refreshFenceScreens();
    const screens=fenceScreens?.length?fenceScreens:zones;
    const toggle=toggleRow('fence_enabled','启用活动围栏',
      !has?'先在桌面划定范围，或选择一块屏幕并使用整屏。':s.follow_enabled?'范围已保存，暂停跟随后生效。':'小猫在围栏内散步、追球和飞扑。可提起小猫换到另一个范围。',renderCurrentPage);
    toggle.querySelector('input').disabled=!has;
    const choose=h('button',{type:'button',class:'btn btn-ink',onClick:pickFence},iconSvg('move'),has?'添加或重画':'在桌面划定');
    const reset=has?h('button',{type:'button',class:'btn btn-quiet',onClick:()=>{
      if(confirm('清除所有屏幕上的围栏？关闭开关可以暂时停用并保留范围。')) saveZones([],false);
    }},'清除全部'):null;
    const active=has && s.fence_enabled && !s.follow_enabled;
    const controls=makeSection('围栏设置',[
      toggle,
      toggleRow('follow_enabled','跟随鼠标','跟随时可自由跨屏。暂停跟随后恢复已启用的围栏。',renderCurrentPage),
      toggleRow('portal','黑洞穿梭','小猫可以穿梭到不相连的范围。与「动作开关」里的黑洞共用一个开关。',renderCurrentPage),
    ],'围栏只限制小猫。球可以滚出围栏，拖回来就能继续玩。');
    const tools=h('div',{class:'setting-row fence-tools','data-search':'划定活动围栏 重新划定 自定义 范围 限制 区域 非跟随 多屏 跨屏',
    },h('div',{class:'row-label'},h('span',{class:'row-title'},'划定活动范围'),
      h('span',{class:'row-hint'},'可跨屏拖选，每屏保留一个矩形。松手确认，Esc 或右键取消。')),
      h('div',{class:'fence-actions'},reset,choose));
    if(state.search.trim()) return [chalkSection(),makeSection('活动围栏',[tools]),controls].filter(Boolean);
    const status=!has?'未划定':!s.fence_enabled?'已停用':active?'已生效':'暂停跟随后生效';
    const badge=h('span',{class:'fence-badge'+(active?' on':'')},status);
    const hint=has?'点选屏幕，拖动虚线框调整位置，拖右下角缩放。两边贴到屏幕交界并留足宽度，小猫就能走过去。':'';
    return [chalkSection(),makeSection('桌面范围',[tools,...(screens.length?[fenceDiagram(screens)]:[])],hint,badge),controls];
  }

  function buildFollowPage() {
    const out = [];
    out.push(
      makeSection(
        '鼠标跟随与追赶',
        [
          desktopToggles()[0],
          sliderRow('pickup_delay','长按提起小猫',0.12,1.2,0.02,'秒',{
            toggleKey:'pickup',hint:'暂停跟随后按住猫身即可提起。直接拖动时更快，移动时小猫跟着转身。'
          }),
          sliderRow('follow_speed', '移动速度', 0.4, 2.0, 0.05, '倍', {hint:'同时调节跟随、巡航、追球和送球的地面速度。飞扑速度单独设置。'}),
          selectRow(
            'follow_position',
            '移动跟随方位',
            POSITIONS.map((label, i) => [label, i]),
            '自动跟随时停在移动轨迹后方；选固定方位时保持在该侧',
            (choice) => {
              if (choice !== 0 && state.settings.follow_gap === 0) {
                state.settings.follow_gap = 80;
                renderCurrentPage();
              }
            }
          ),
          sliderRow('follow_gap', '跟随保持距离', 0, 160, 1, '点'),
          sliderRow('follow_ms', '跟随响应延迟', 0, 140, 1, '毫秒', { integer: true }),
          sliderRow('move_px', '站立起步距离', 0, 12, 0.5, '像素'),
          sliderRow('sit_move_px', '坐下起身距离', 0, 25, 0.5, '像素'),
        ]
      )
    );

    out.splice(0,0,makeSection('暂停跟随时的自由活动', [
      toggleRow('roam_enabled','自由活动','自己散步、小跑，玩球结束后也会走一走。关闭后仍可单独玩球。',renderCurrentPage),
      selectRow('roam_interest','活动偏好',[
        ['随兴趣',0],['随处走走',1],['找鼠标玩',2],['看画面变化',3]
      ],'选「看画面变化」会优先走近变化处。「随兴趣」只会偶尔过去。',renderCurrentPage),
      sliderRow('roam_interval','散步间隔',4,90,1,'秒',{integer:true,hint:'大致的等待时间，偶尔也会多睡一会儿。'})
    ],'',h('button',{type:'button',class:'link-btn',onClick:()=>switchPage('fence')},'活动围栏 ›')));
    const access = screenAccessButton();
    const cfg = state.settings;
    const approachHint = !cfg.roam_enabled ? '开启上方的「自由活动」后可以走过去。'
      : !cfg.screen_gaze ? '需要开启「停稳后观察画面变化」。'
      : ![0,3].includes(cfg.roam_interest) ? '请把活动偏好改为「看画面变化」或「随兴趣」。'
      : '看到消息通知、视频等画面变化时，先看一会儿，再走近或小跑过去。关闭后只用目光追踪。';
    out.splice(1,0,makeSection('画面观察', [
      toggleRow('screen_gaze', '停稳后观察画面变化', '暂停跟随后，在清醒、空闲时观察小猫所在的屏幕。',renderCurrentPage),
      toggleRow('roam_screen', '走近变化区域观察', approachHint),
      sliderRow('roam_screen_gap', '观察距离', 64,480,8,'点',{
        integer:true, hint:'与变化区域中心的最小间距。大尺寸小猫会额外留出空间。'
      }),
      segmentedRow('focus_nearest', '优先看哪里', [['变化最大', false], ['离猫最近', true]],
        '每次只看一处。拿起球时优先看球。'),
    ], h('span',{},h('strong',{id:'screen-status'},'正在检查观察状态'),h('br'), '仅在本机比较低分辨率的明暗变化，不保存或上传画面。关闭或无法访问时，清醒停稳后看附近的球，没有球时看鼠标。'), access));
    queueMicrotask(refreshScreenStatus);
    out.push(buildGaitSettings());
    out.push(
      makeSection(
        '停步回正与待机落点',
        [
          selectRow('idle_position', '静止待机落点', IDLE_POSITIONS.map((label, i) => [label, i]), '独立于移动时的跟随方位，停步后绕鼠标走到该处再坐下'),
          sliderRow('idle_gap', '静止待机距离', 0, 160, 1, '点', { hint: '0 表示按角色自动决定间距' }),
          sliderRow('turn_rate', '移动转身速度', 0.4, 2.0, 0.01, '倍'),
          sliderRow('home_speed', '回正绕行角速度', 60, 300, 5, '°/秒'),
          sliderRow('return_delay', '停步回正等待', 0, 3.0, 0.01, '秒', { toggleKey: 'reposition' }),
        ]
      )
    );

    out.push(
      makeSection(
        '转向与后退',
        [
          sliderRow('reverse_px', '后退转身距离', 4, 55, 0.5, '像素', { toggleKey: 'backstep', hint: '慢慢后退时保持朝向，加速且超过这段距离才转身' }),
          sliderRow('resume_turn_px', '停稳后重新转向距离', 0, 12, 0.5, '像素'),
          sliderRow('resume_hold_s', '轻推暂缓回正时长', 0, 0.5, 0.01, '秒'),
        ]
      )
    );
    out.push(
      makeSection(
        '屏幕边缘',
        [
          toggleRow('edge', '靠近屏幕边缘自动转身让位'),
          toggleRow('edge_line', '贴近顶边时显示前爪引导细线'),
          sliderRow('edge_range', '屏幕边缘感应范围', 0.5, 2.0, 0.05, '倍'),
          sliderRow('edge_glide', '沿侧边快速下落探出幅度', 0, 1.0, 0.05, '倍'),
          sliderRow('corner_arc', '屏幕上角摆动幅度', 0, 1.0, 0.05, '倍'),
          sliderRow('corner_min', '顶角摆动触发距离倍率', 0.5, 3.0, 0.05, '倍'),
          sliderRow('edge_fold_s', '顶边趴下前收爪时长', 0.15, 1.0, 0.01, '秒'),
          sliderRow('edge_swing_s', '顶边松爪引导线回摆时长', 0.2, 1.5, 0.05, '秒'),
        ]
      )
    );
    return out.filter(Boolean);
  }

  function buildMotionPage() {
    const out = [];
    if (!state.settings.actions_enabled) {
      out.push(makeSection('', [toggleRow('actions_enabled', '启用桌面动作', '总开关已关闭，开启后可分别设置动作', renderCurrentPage)]));
    }
    out.push(actionParameters('黑洞穿梭', 'portal', '可滚进滚出，穿梭途中拨动滚轮也能接上翻滚', [
      sliderRow('portal_min', '黑洞穿梭距离', 480, 2400, 20, '单位', {
        hint: '只看落后距离，和飞扑开关、跟随速度无关',
      }),
    ]));
    out.push(buildGaitSettings(true));
    // Wheel direction combined helper + underlying scroll_up / scroll_down fields
    const wheelMode = state.settings.scroll_up && state.settings.scroll_down
      ? 'both'
      : state.settings.scroll_up
        ? 'up'
        : 'down';
    const wheelSeg = h('div', { class: 'segmented' });
    for (const [label, mode] of [['双向', 'both'], ['仅向上/左', 'up'], ['仅向下/右', 'down']]) {
      wheelSeg.append(
        h('button', {
          type: 'button',
          class: wheelMode === mode ? 'active' : '',
          onClick: () => {
            state.settings.scroll_up = mode !== 'down';
            state.settings.scroll_down = mode !== 'up';
            scheduleSave(true);
            renderCurrentPage();
          },
        }, label)
      );
    }
    const wheelRow = h(
      'div',
      { class: 'setting-row' },
      h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, '滚轮触发方向')),
      wheelSeg
    );
    wheelRow.dataset.search = '滚轮触发方向 scroll_up scroll_down';

    out.push(actionParameters('滚轮翻滚', 'scroll', '随滚轮或触控板的实际滚动速度变化', [
      sliderRow('scroll_speed', '翻滚速度倍率', 0.5, 2.0, 0.05, '倍'),
      sliderRow('scroll_turns', '单次翻滚圈数', 1, 5, 1, '圈', { integer: true, hint: '轻拨一次完成设定圈数。持续滚动时连贯翻滚，松手后站稳。' }),
      wheelRow,
      sliderRow('scroll_tail', '停滚惯性时长', 0.05, 0.5, 0.01, '秒'),
    ]));
    out.push(
      makeSection(
        '摇晃反应',
        [
          sliderRow('shake_px', '轻摇呼噜转身距离', 6, 60, 1, '像素', { toggleKey: 'soft_shake', hint: '小幅往返轻摇冒出爱心与呼噜波纹' }),
          sliderRow('spin_px', '快摇眩晕摔倒距离', 25, 180, 1, '像素', { toggleKey: 'hard_shake', hint: '连续大幅快速往返时转圈晕倒在原地' }),
          sliderRow('spin_speed', '重摇最低触发速度', 300, 4000, 10, '像素/秒'),
          sliderRow('shake_window', '连续往返判定时限', 0.3, 2.0, 0.05, '秒'),
        ]
      )
    );

    return out.filter(Boolean);
  }

  // --- Page 3: Click, Drag & System Reactions ---
  function buildClickPage() {
    const out = [];
    out.push(
      makeSection(
        '鼠标按键与拍爪',
        [
          toggleRow('left_click', '主键（左键）伸左爪拍击'),
          toggleRow('right_click', '副键（右键）伸右爪拍击'),
          toggleRow('middle_click', '中键（滚轮按下）双前爪合扑'),
          toggleRow('chord', '左右键同时按下合并为双爪合扑'),
          sliderRow('click_speed', '单次拍爪动作速度', 0.5, 2.0, 0.05, '倍'),
          sliderRow('combo_speed', '双击与连点加速', 1.0, 3.0, 0.05, '倍'),
          sliderRow('chord_ms', '双键同时按下合并窗口', 0, 150, 1, '毫秒', { integer: true }),
          sliderRow('impact_ms', '爪垫落点闪光短线时长', 50, 300, 5, '毫秒', { toggleKey: 'impact_fx' }),
          sliderRow('hold_delay', '长按伸展延迟', 0.12, 1.0, 0.01, '秒', { toggleKey: 'hold', hint: '停住长按时，前爪按住指针，后腿挪到侧面' }),
          sliderRow('combo_ms', '双击与连击判定间隔', 80, 800, 5, '毫秒'),
        ]
      )
    );

    out.push(
      makeSection(
        '普通拖动与文本划词避让',
        [
          sliderRow('drag_px', '普通拖动进入门槛', 2, 40, 0.5, '像素', { toggleKey: 'drag' }),
          sliderRow('select_px', '文本 I 形光标划词门槛', 1, 20, 0.5, '像素', { toggleKey: 'text', hint: '拖选文字时主动避开当前行与选区' }),
          sliderRow('drag_reach', '慢拖双爪前伸幅度', 0, 1.0, 0.05, '倍'),
          sliderRow('drag_close', '拖动/划词时靠近光标程度', 0, 1.0, 0.05, '倍', { hint: '设为 0 时大幅退让留空' }),
          sliderRow('drag_rebound', '松开鼠标双爪回弹幅度', 0, 1.0, 0.05, '倍'),
          sliderRow('drag_tail', '普通拖动松手后停留时长', 0, 2.0, 0.01, '秒'),
          sliderRow('selection_tail', '文本划词松手后停留时长', 0, 2.0, 0.01, '秒'),
          sliderRow('release_px', '松手后提前恢复跟随距离', 0, 60, 0.5, '像素'),
          sliderRow('drag_resume_px', '快速反拖转身距离', 0, 60, 0.5, '像素', { hint: '长按慢退时后脚倒着挪，持续快速反拖才转身' }),
        ]
      )
    );

    out.push(
      makeSection(
        '系统指针与音量反馈',
        [
          toggleRow('resize_pose', '窗口移动/边框缩放指针时俯身伸爪'),
          toggleRow('forbidden_pose', '禁止操作指针时收爪垂耳避让'),
          toggleRow('loading', '系统忙碌时显示加载转轮', '头部轻轻摆动，走跑、转身和拍击照常进行。'),
          toggleRow('volume', '系统输出音量变化或静音时张嘴喵叫'),
        ]
      )
    );
    return out.filter(Boolean);
  }

  // --- Page 4: Rest Schedule & 48 Event Speech Bubbles ---
  function buildRestPage() {
    const out = [];
    const resetScheduleBtn = h(
      'button',
      {
        type: 'button',
        class: 'link-btn',
        onClick: () => {
          const curSkin = state.skins.find((s) => s.name === state.settings.skin);
          const isCol = curSkin && curSkin.style === 'columbia';
          state.settings.custom_rest_schedule = false;
          state.settings.sit = true;
          state.settings.stretch = true;
          state.settings.lie = true;
          state.settings.sleep = true;
          state.settings.sit_after = isCol ? 3.2 : 6.0;
          state.settings.stretch_after = 10.1;
          state.settings.lie_after = 13.0;
          state.settings.sleep_after = 40.0;
          state.settings.nap_after = isCol ? 8.0 : 3.25;
          scheduleSave(true);
          renderCurrentPage();
          toast('已恢复按角色自动作息');
        },
      },
      state.settings.custom_rest_schedule ? '已使用自定义时间表 · 点此恢复角色默认' : '当前跟随角色默认作息'
    );

    const onStageEdit = (key) => {
      state.settings.custom_rest_schedule = true;
      reorderRestSchedule(key);
      renderCurrentPage();
    };

    out.push(
      makeSection(
        '静止休息时间轴（从最后一次鼠标活动起算）',
        [
          sliderRow('sit_after', '静止后坐下', 1, 60, 0.1, '秒', {
            toggleKey: 'sit', hint: '跟随时按此时间坐下。暂停跟随后，小猫停稳会先收腿再坐好。',
            onCommit: (_, commit) => { if (commit) onStageEdit('sit_after'); else state.settings.custom_rest_schedule = true; },
            onToggle: () => onStageEdit('sit_after'),
          }),
          sliderRow('stretch_after', '伸懒腰', 2, 120, 0.1, '秒', {
            toggleKey: 'stretch',
            onCommit: (_, commit) => { if (commit) onStageEdit('stretch_after'); else state.settings.custom_rest_schedule = true; },
            onToggle: () => onStageEdit('stretch_after'),
          }),
          sliderRow('lie_after', '趴下休息', 3, 180, 0.1, '秒', {
            toggleKey: 'lie',
            onCommit: (_, commit) => { if (commit) onStageEdit('lie_after'); else state.settings.custom_rest_schedule = true; },
            onToggle: () => onStageEdit('lie_after'),
          }),
          sliderRow('sleep_after', '蜷缩熟睡', 4, 600, 0.5, '秒', {
            toggleKey: 'sleep',
            onCommit: (_, commit) => { if (commit) onStageEdit('sleep_after'); else state.settings.custom_rest_schedule = true; },
            onToggle: () => onStageEdit('sleep_after'),
          }),
          toggleRow('signature', '坐下后展示角色招牌动作', '小黑喵卷尾、芝麻酥喵抱饭碗'),
          toggleRow('columbia_sit', '哥伦比亚喵闭眼坐姿'),
          toggleRow('sleep_fx', '熟睡时头顶飘出 Zzz 字母'),
        ],
        '已启用的相邻阶段自动保持至少 0.5 秒间隔。',
        resetScheduleBtn
      )
    );

    out.push(makeSection('暂停跟随时的睡眠', [
      sliderRow('parked_sleep_s','熟睡多久后醒来',3,1800,1,'秒',{
        integer:true,toggleKey:'parked_sleep_timer',hint:'完全睡着后开始计时。关闭后可以一直睡。'
      }),
      sliderRow('parked_wake_chance','轻拍唤醒概率',0,100,1,'%',{
        integer:true,toggleKey:'parked_pat',hint:'左键点在小猫身上才算轻拍。100% 总会醒，0% 让它继续睡。'
      }),
      toggleRow('parked_tail_reply','不想醒时扫一下尾巴','尾巴扫过轻拍的位置，向外甩开，再收回来继续睡。')
    ],'轻拍仍会点击下面的窗口。睡眠计时和轻拍都不会让小猫移动到鼠标旁。'));

    out.push(
      makeSection(
        '唤醒、呼吸与待机小动作细节',
        [
          sliderRow('stretch_s', '伸懒腰持续时长', 1.4, 5.6, 0.05, '秒'),
          sliderRow('sleep_blend_s', '入睡蜷身过渡时长', 0.5, 3.0, 0.05, '秒'),
          sliderRow('wake_px', '熟睡轻移唤醒距离', 1, 50, 1, '像素', { toggleKey: 'wake' }),
          sliderRow('wake_s', '轻推睁眼伸展时长', 1.4, 5.6, 0.05, '秒'),
          sliderRow('nap_after', '短暂唤醒后快速再睡', 3, 20, 0.1, '秒', { toggleKey: 'quick_nap' }),
          sliderRow('nap_cancel', '持续活动恢复正常作息门槛', 0.25, 5.0, 0.05, '秒'),
          toggleRow('blink_fx', '自然随机眨眼'),
          toggleRow('ear_fx', '待机与睡梦中耳朵轻抖'),
          toggleRow('idle_fx', '启用身体轻摇、摆尾、洗脸与打盹'),
          sliderRow('idle_sway', '身体呼吸轻摇幅度', 0, 2.0, 0.05, '倍'),
          sliderRow('tail_sway', '待机尾巴摆动幅度', 0, 2.0, 0.05, '倍'),
          sliderRow('groom_delay', '坐下后开始洗脸延迟', 0, 25, 0.05, '秒', { toggleKey: 'groom' }),
          sliderRow('groom_s', '洗脸持续时长', 0.8, 4.0, 0.05, '秒'),
          sliderRow('doze_delay', '趴下后开始打盹延迟', 0, 60, 0.1, '秒', { toggleKey: 'doze' }),
          sliderRow('doze_s', '打盹困意加深时长', 1, 20, 0.5, '秒'),
          sliderRow('blink_min_s', '最短眨眼间隔', 0.5, 30, 0.05, '秒'),
          sliderRow('blink_max_s', '最长眨眼间隔', 0.5, 30, 0.05, '秒'),
          sliderRow('blink_s', '单次眨眼闭合时长', 0.12, 0.32, 0.01, '秒'),
          sliderRow('ear_min_s', '最短动耳间隔', 0.5, 30, 0.05, '秒'),
          sliderRow('ear_max_s', '最长动耳间隔', 0.5, 30, 0.05, '秒'),
          sliderRow('awake_breath_s', '清醒呼吸周期', 1.5, 8.0, 0.05, '秒'),
          sliderRow('sleep_breath_s', '熟睡呼吸周期', 2.0, 8.0, 0.05, '秒'),
          sliderRow('sleep_z_s', '睡眠飘字上升周期', 1.5, 8.0, 0.05, '秒'),
          sliderRow('sleep_return_s', '熟睡让位后回落延时', 0, 0.5, 0.01, '秒'),
        ]
      )
    );

    return out.filter(Boolean);
  }

  function buildBubblePage() {
    const out = [makeSection('气泡触发条件', [
      sliderRow('sharp_turn_deg', '急转气泡最小转角', 45, 175, 5, '度'),
      sliderRow('sharp_turn_gap', '急转气泡最短间隔', 0, 1.0, 0.01, '秒'),
      sliderRow('brake_speed', '急停气泡前最低速度', 80, 2000, 10, '像素/秒'),
      sliderRow('stop_delay', '停步气泡判定等待', 0.05, 0.5, 0.01, '秒'),
      sliderRow('scroll_stop_s', '停滚气泡判定时间', 0, 1.0, 0.01, '秒'),
      sliderRow('long_press', '长按文字气泡触发时间', 0.12, 2.0, 0.01, '秒'),
      sliderRow('drag_pause_s', '按住停顿气泡判定时间', 0.1, 3.0, 0.01, '秒'),
    ])];
    // Speech Bubbles Section (Volume + 48 Event Captions)
    const volTextInput = h('input', {
      type: 'text',
      class: 'text-box',
      maxlength: '12',
      placeholder: '留空默认 MEOW!',
      value: state.settings.bubble_text || '',
    });
    volTextInput.addEventListener('change', () => {
      state.settings.bubble_text = Array.from(volTextInput.value.trim()).slice(0, 8).join('');
      volTextInput.value = state.settings.bubble_text;
      scheduleSave(true);
    });
    const volRow = h(
      'div',
      { class: 'setting-row' },
      h('div', { class: 'row-label' }, h('span', { class: 'row-title' }, '音量默认气泡文字'), h('span', { class: 'row-hint' }, '最多 8 个字符，留空时显示手绘 MEOW!')),
      volTextInput
    );
    volRow.dataset.search = '音量默认气泡文字 bubble_text meow';

    const bubbleRows = h(
      'div',
      { class: 'section-rows' },
      toggleRow('bubble', '显示音量变化文字气泡'),
      volRow,
      sliderRow('say_seconds', '交互事件气泡停留时长', 0.4, 3.0, 0.1, '秒', { hint: '下方填写文案的动作触发时在头顶弹出气泡' })
    );

    SAY_GROUPS.forEach((grp, gi) => {
      const q = state.search.trim().toLowerCase();
      const items = q
        ? grp.items.filter(([k, label, ex]) => `${k} ${label} ${ex}`.toLowerCase().includes(q))
        : grp.items;
      if (!items.length) return;

      const grid = h('div', { class: 'bubble-grid' });
      items.forEach(([key, label, example]) => {
        const inp = h('input', {
          type: 'text',
          class: 'text-box',
          placeholder: `如：${example}`,
          value: state.settings[key] || '',
        });
        inp.addEventListener('change', () => {
          state.settings[key] = Array.from(inp.value.trim()).slice(0, 8).join('');
          inp.value = state.settings[key];
          scheduleSave(true);
        });
        grid.append(h('label', { class: 'bubble-item' }, h('span', {}, label), inp));
      });

      const grpActions = h(
        'div',
        { style: 'display:flex;gap:6px' },
        h('button', {
          type: 'button',
          class: 'btn btn-quiet btn-sm',
          onClick: (e) => {
            e.preventDefault();
            let filled = 0;
            grp.items.forEach(([key, , ex]) => {
              if (!state.settings[key]) {
                state.settings[key] = ex;
                filled++;
              }
            });
            if (filled > 0) {
              scheduleSave(true);
              renderCurrentPage();
              toast(`已补全 ${filled} 条示例台词`);
            }
          },
        }, '补全示例'),
        h('button', {
          type: 'button',
          class: 'btn btn-quiet btn-sm',
          onClick: (e) => {
            e.preventDefault();
            grp.items.forEach(([key]) => { state.settings[key] = ''; });
            scheduleSave(true);
            renderCurrentPage();
            toast('已清空本组气泡文案');
          },
        }, '清空本组')
      );

      const det = h(
        'details',
        { class: 'bubble-group', open: gi === 0 || Boolean(q) },
        h('summary', {}, h('span', {}, grp.title), grpActions),
        grid
      );
      bubbleRows.append(det);
    });

    const filter = state.search.trim().toLowerCase();
    if (filter) {
      for (const row of bubbleRows.querySelectorAll('.setting-row')) {
        if (!row.dataset.search?.includes(filter)) row.remove();
      }
    }
    if (bubbleRows.children.length) out.push(
      h(
        'div',
        { class: 'section-block' },
        h('div', { class: 'section-title' }, h('span', {}, '语音与 48 项事件气泡（每项最多 8 字，留空则不弹出）')),
        bubbleRows
      )
    );
    return out.filter(Boolean);
  }

  // --- Page 5: 3D Character Workshop & Multi-Layer / Multi-Pose Brush Studio ---
  let wsFrameInFlight = false;
  let wsLoadedRev = -1;
  let strokeQueue = [];
  let strokeFlushBusy = false;

  async function refreshWorkshopCanvas() {
    const cvs = $('wsCanvas');
    if (!cvs || !state.workshop) return;
    const targetRev = state.workshop.rev;
    if (wsFrameInFlight) return;
    wsFrameInFlight = true;
    try {
      const buf = await fetchRgba(`/api/workshop/frame?rev=${targetRev}`);
      paintRgbaCanvas(cvs, buf, state.workshop.res || 360);
      wsLoadedRev = targetRev;
      drawRefPhotoCanvas();
    } catch {
      /* ignore */
    } finally {
      wsFrameInFlight = false;
      if (state.workshop && wsLoadedRev !== state.workshop.rev) {
        refreshWorkshopCanvas();
      }
    }
  }

  function drawRefPhotoCanvas() {
    const refCvs = $('wsRefCanvas');
    const mainCvs = $('wsCanvas');
    if (!refCvs || !mainCvs) return;
    const size = state.workshop ? state.workshop.res : 360;
    refCvs.width = size;
    refCvs.height = size;
    const ctx = refCvs.getContext('2d');
    ctx.clearRect(0, 0, size, size);
    if (state.refPhoto.img) {
      const img = state.refPhoto.img;
      const factor = Math.min(size / img.width, size / img.height) * (state.refPhoto.zoom / 100);
      const w = img.width * factor;
      const hImg = img.height * factor;
      ctx.drawImage(img, (size - w) / 2 + state.refPhoto.panX, (size - hImg) / 2 + state.refPhoto.panY, w, hImg);
      mainCvs.style.opacity = String(state.refPhoto.modelOpacity / 100);
    } else {
      mainCvs.style.opacity = '1';
    }
  }

  function drawBrushOverlay(normX, normY) {
    const ov = $('wsOverlayCanvas');
    if (!ov) return;
    const rect = ov.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const w = Math.max(1, Math.round(rect.width * dpr));
    const hPx = Math.max(1, Math.round(rect.height * dpr));
    if (ov.width !== w || ov.height !== hPx) {
      ov.width = w;
      ov.height = hPx;
    }
    const ctx = ov.getContext('2d');
    ctx.clearRect(0, 0, w, hPx);
    if (normX == null || (state.wsTool !== 'brush' && state.wsTool !== 'erase')) return;
    const rPx = (state.brush.radius / 160) * w;
    const cx = normX * w;
    const cy = normY * hPx;
    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, Math.max(2, rPx), 0, Math.PI * 2);
    ctx.strokeStyle = state.wsTool === 'erase' ? '#ffffff' : state.brush.color;
    ctx.lineWidth = 1.8 * dpr;
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(cx, cy, Math.max(2, rPx) + 1.2 * dpr, 0, Math.PI * 2);
    ctx.strokeStyle = 'rgba(0,0,0,0.45)';
    ctx.lineWidth = 1 * dpr;
    ctx.stroke();
    ctx.restore();
  }

  async function flushStrokeQueue() {
    if (strokeFlushBusy || !strokeQueue.length) return;
    strokeFlushBusy = true;
    while (strokeQueue.length) {
      const batch = strokeQueue.splice(0, strokeQueue.length);
      try {
        const res = await rpc('workshop_stroke_move', { points: batch });
        if (state.workshop) state.workshop.rev = res.rev;
        await refreshWorkshopCanvas();
      } catch {
        break;
      }
    }
    strokeFlushBusy = false;
  }

  function buildWorkshopPage() {
    const ws = state.workshop;
    if (!ws) return [h('p', {}, '正在初始化 3D 工坊…')];

    const refCanvas = h('canvas', { id: 'wsRefCanvas', width: 360, height: 360 });
    const mainCanvas = h('canvas', { id: 'wsCanvas', width: 360, height: 360 });
    const overlayCanvas = h('canvas', { id: 'wsOverlayCanvas', width: 360, height: 360 });

    const updateCursorStyle = () => {
      mainCanvas.style.cursor =
        state.wsTool === 'brush' || state.wsTool === 'erase'
          ? 'none'
          : state.wsTool === 'eyedrop'
            ? 'crosshair'
            : 'grab';
    };
    updateCursorStyle();

    let dragMode = null;
    let lastPt = null;
    let spaceHeld = false;

    const normCoord = (e) => {
      const r = mainCanvas.getBoundingClientRect();
      return [
        clampVal((e.clientX - r.left) / Math.max(1, r.width), 0, 1),
        clampVal((e.clientY - r.top) / Math.max(1, r.height), 0, 1),
      ];
    };

    mainCanvas.addEventListener('pointermove', (e) => {
      const [nx, ny] = normCoord(e);
      drawBrushOverlay(nx, ny);
      if (!dragMode) return;
      const dx = nx - lastPt[0];
      const dy = ny - lastPt[1];
      lastPt = [nx, ny];

      if (dragMode === 'paint') {
        strokeQueue.push([nx, ny]);
        flushStrokeQueue();
      } else if (dragMode === 'orbit') {
        const nextYaw = (((ws.yaw + dx * 260 + 180) % 360) + 360) % 360 - 180;
        const nextPitch = clampVal(ws.pitch + dy * 150, -45, 65);
        ws.yaw = Math.round(nextYaw);
        ws.pitch = Math.round(nextPitch);
        rpc('workshop_view', { yaw: ws.yaw, pitch: ws.pitch }).then((r) => {
          ws.rev = r.rev;
          const yEl = $('wsYawSlider');
          const pEl = $('wsPitchSlider');
          if (yEl) yEl.value = String(ws.yaw);
          if (pEl) pEl.value = String(ws.pitch);
          refreshWorkshopCanvas();
        });
      } else if (dragMode === 'panPhoto') {
        const sz = ws.res || 360;
        state.refPhoto.panX += dx * sz;
        state.refPhoto.panY += dy * sz;
        drawRefPhotoCanvas();
      } else if (dragMode === 'move3d') {
        const kind = state.wsLayerKind;
        const idx = state.wsSelected3d[kind] || 0;
        rpc('workshop_place_layer', { group: kind, index: idx, dx, dy }).then((nextState) => {
          state.workshop = nextState;
          refreshWorkshopCanvas();
        });
      }
    });

    mainCanvas.addEventListener('pointerleave', () => drawBrushOverlay(null, null));

    mainCanvas.addEventListener('pointerdown', async (e) => {
      const [nx, ny] = normCoord(e);
      lastPt = [nx, ny];
      mainCanvas.setPointerCapture(e.pointerId);

      // Right-click, Middle-click, Alt+click, or Space+click always orbits 3D camera!
      if (e.button === 1 || e.button === 2 || e.altKey || spaceHeld || state.wsTool === 'orbit') {
        e.preventDefault();
        dragMode = 'orbit';
        return;
      }

      if (state.wsTool === 'eyedrop') {
        // Sample reference photo if opaque under cursor and model faded, else sample rendered 3D cat
        if (state.refPhoto.img && state.refPhoto.modelOpacity < 50) {
          const refCtx = refCanvas.getContext('2d');
          const px = refCtx.getImageData(Math.floor(nx * refCanvas.width), Math.floor(ny * refCanvas.height), 1, 1).data;
          if (px[3] > 16) {
            const hex = '#' + [px[0], px[1], px[2]].map((c) => c.toString(16).padStart(2, '0')).join('');
            state.brush.color = hex;
            state.wsTool = 'brush';
            renderCurrentPage();
            toast(`已吸取参考图颜色 ${hex}`);
            return;
          }
        }
        const res = await rpc('workshop_eyedrop', { x: nx, y: ny });
        if (res.color) {
          state.brush.color = res.color;
          state.wsTool = 'brush';
          renderCurrentPage();
          toast(`已吸取模型颜色 ${res.color}`);
        } else {
          toast('请点击猫咪模型上有颜色的区域');
        }
        return;
      }

      if (state.wsTool === 'move') {
        if (state.refPhoto.img && state.wsTab !== 'layers3d') {
          dragMode = 'panPhoto';
        } else {
          await rpc('workshop_snapshot');
          dragMode = 'move3d';
        }
        return;
      }

      if (state.wsTool === 'brush' || state.wsTool === 'erase') {
        dragMode = 'paint';
        strokeQueue = [];
        try {
          const res = await rpc('workshop_stroke_begin', {
            x: nx,
            y: ny,
            color: state.brush.color,
            radius: state.brush.radius,
            hardness: state.brush.hardness,
            opacity: state.brush.opacity,
            erase: state.wsTool === 'erase',
            mirror: state.brush.mirror,
          });
          ws.rev = res.rev;
          refreshWorkshopCanvas();
        } catch (err) {
          dragMode = null;
          toast(err.message);
        }
      }
    });

    const endPointer = async () => {
      if (!dragMode) return;
      const prevMode = dragMode;
      dragMode = null;
      if (prevMode === 'paint') {
        await flushStrokeQueue();
        try {
          state.workshop = await rpc('workshop_stroke_end');
          updateWorkshopHistoryButtons();
          if (state.wsTab === 'paint') renderWorkshopInspector();
        } catch { /* ignore */ }
      } else if (prevMode === 'move3d' && state.wsTab === 'layers3d') {
        renderWorkshopInspector();
      }
    };
    mainCanvas.addEventListener('pointerup', endPointer);
    mainCanvas.addEventListener('pointercancel', endPointer);
    mainCanvas.addEventListener('contextmenu', (e) => e.preventDefault());

    // Wheel zooms brush radius when Shift held, else orbits yaw
    mainCanvas.addEventListener('wheel', (e) => {
      e.preventDefault();
      if (e.shiftKey) {
        state.brush.radius = clampVal(Math.round((state.brush.radius - e.deltaY * 0.02) * 2) / 2, 0.5, 32);
        const [nx, ny] = normCoord(e);
        drawBrushOverlay(nx, ny);
        if (state.wsTab === 'paint') renderWorkshopInspector();
      } else {
        ws.yaw = Math.round((((ws.yaw - e.deltaX * 0.4 - e.deltaY * 0.25 + 180) % 360) + 360) % 360 - 180);
        rpc('workshop_view', { yaw: ws.yaw }).then((r) => {
          ws.rev = r.rev;
          const yEl = $('wsYawSlider');
          if (yEl) yEl.value = String(ws.yaw);
          refreshWorkshopCanvas();
        });
      }
    }, { passive: false });

    const tools = [
      ['brush', 'brush', '画笔'],
      ['erase', 'erase', '橡皮'],
      ['eyedrop', 'eyedrop', '吸管'],
      ['orbit', 'orbit', '视角'],
      ['move', 'move', '移动'],
    ];
    const toolBar = h(
      'div',
      { class: 'ws-pill-bar' },
      tools.map(([id, ico, label]) =>
        h('button', {
          type: 'button',
          class: 'tool-btn' + (state.wsTool === id ? ' active' : ''),
          onClick: () => {
            state.wsTool = id;
            renderCurrentPage();
          },
        }, iconSvg(ico), label)
      )
    );

    const historyBar = h(
      'div',
      { class: 'ws-pill-bar' },
      h('button', {
        id: 'wsBtnUndo',
        type: 'button',
        class: 'tool-btn',
        disabled: !ws.can_undo,
        title: '撤销 (Cmd/Ctrl+Z)',
        onClick: async () => {
          state.workshop = await rpc('workshop_undo');
          renderCurrentPage();
        },
      }, iconSvg('undo'), '撤销'),
      h('button', {
        id: 'wsBtnRedo',
        type: 'button',
        class: 'tool-btn',
        disabled: !ws.can_redo,
        title: '重做 (Cmd/Ctrl+Shift+Z)',
        onClick: async () => {
          state.workshop = await rpc('workshop_redo');
          renderCurrentPage();
        },
      }, iconSvg('redo'), '重做'),
      h('button', {
        type: 'button',
        class: 'tool-btn' + (!ws.show_parts ? ' active' : ''),
        title: '暂时隐藏配饰以便涂抹下方毛色',
        onClick: async () => {
          const r = await rpc('workshop_view', { show_parts: !ws.show_parts });
          ws.show_parts = r.show_parts;
          ws.rev = r.rev;
          renderCurrentPage();
        },
      }, ws.show_parts ? '配饰可见' : '穿透配饰'),
      h('button', {
        type: 'button',
        class: 'tool-btn',
        onClick: () => {
          state.wsDarkStage = !state.wsDarkStage;
          $('wsViewport')?.classList.toggle('dark-stage', state.wsDarkStage);
        },
      }, '底色')
    );

    const poses = ['站立', '坐姿', '招牌', '伸懒腰', '趴下', '睡觉', '行走'];
    const poseSeg = h(
      'div',
      { class: 'segmented' },
      poses.map((label, idx) =>
        h('button', {
          type: 'button',
          class: ws.pose === idx ? 'active' : '',
          onClick: async () => {
            const r = await rpc('workshop_view', { pose: idx });
            ws.pose = r.pose;
            ws.rev = r.rev;
            renderCurrentPage();
          },
        }, label)
      )
    );

    const quickAngles = [
      ['正面', 0, 22], ['斜侧', 45, 22], ['侧面', 90, 20],
      ['背面', 180, 22], ['仰视下巴/肚皮', 0, -32], ['俯视背部', 25, 56],
    ];

    const stageCard = h(
      'div',
      { class: 'ws-stage-card' },
      h(
        'div',
        { id: 'wsViewport', class: 'ws-viewport' + (state.wsDarkStage ? ' dark-stage' : '') },
        h('div', { class: 'ws-floating-top' }, toolBar, historyBar),
        h('div', { class: 'ws-paint-area' },
          h('div', { class: 'ws-canvas-box' }, refCanvas, mainCanvas, overlayCanvas)),
        h(
          'div',
          { class: 'ws-hint-banner' },
          state.wsTool === 'brush' || state.wsTool === 'erase'
            ? '左键在模型表面直接绘制 · 右键拖动（或按住 Alt）旋转 3D 视角 · Shift+滚轮调笔刷大小'
            : '左键拖动旋转视角 · 可随时切换下方姿态检查各动作接缝'
        )
      ),
      h(
        'div',
        { class: 'ws-bottom-bar' },
        h('div', { class: 'ws-bar-row' }, h('span', { style: 'font-size:12px;color:var(--text-secondary)' }, '涂装姿态：'), poseSeg),
        h(
          'div',
          { class: 'ws-bar-row' },
          quickAngles.map(([label, y, p]) =>
            h('button', {
              type: 'button',
              class: 'btn btn-soft',
              style: 'padding:3px 8px;font-size:11.5px',
              onClick: async () => {
                const r = await rpc('workshop_view', { yaw: y, pitch: p });
                ws.yaw = r.yaw;
                ws.pitch = r.pitch;
                ws.rev = r.rev;
                renderCurrentPage();
              },
            }, label)
          ),
          h('span', { style: 'font-size:11.5px;color:var(--text-secondary);margin-left:auto' }, '水平'),
          h('input', {
            id: 'wsYawSlider',
            type: 'range',
            min: -180,
            max: 180,
            value: ws.yaw,
            style: 'max-width:95px',
            onInput: (e) => {
              ws.yaw = Number(e.target.value);
              rpc('workshop_view', { yaw: ws.yaw }).then((r) => { ws.rev = r.rev; refreshWorkshopCanvas(); });
            },
          }),
          h('span', { style: 'font-size:11.5px;color:var(--text-secondary)' }, '俯仰'),
          h('input', {
            id: 'wsPitchSlider',
            type: 'range',
            min: -45,
            max: 65,
            value: ws.pitch,
            style: 'max-width:80px',
            onInput: (e) => {
              ws.pitch = Number(e.target.value);
              rpc('workshop_view', { pitch: ws.pitch }).then((r) => { ws.rev = r.rev; refreshWorkshopCanvas(); });
            },
          })
        ),
        h(
          'div',
          { class: 'ws-bar-row' },
          h('button', {
            type: 'button',
            class: 'btn btn-quiet btn-sm',
            onClick: () => $('fileRefPhoto').click(),
          }, state.refPhoto.img ? '更换参考图' : [iconSvg('plus'), '垫底参考图描摹']),
          state.refPhoto.img && [
            h('span', { style: 'font-size:11.5px;color:var(--text-secondary)' }, '图缩放'),
            h('input', {
              type: 'range', min: 20, max: 280, value: state.refPhoto.zoom, style: 'max-width:80px',
              onInput: (e) => { state.refPhoto.zoom = Number(e.target.value); drawRefPhotoCanvas(); },
            }),
            h('span', { style: 'font-size:11.5px;color:var(--text-secondary)' }, '模型不透明度'),
            h('input', {
              type: 'range', min: 15, max: 100, value: state.refPhoto.modelOpacity, style: 'max-width:80px',
              onInput: (e) => { state.refPhoto.modelOpacity = Number(e.target.value); drawRefPhotoCanvas(); },
            }),
            h('button', {
              type: 'button', class: 'btn btn-soft', style: 'padding:2px 7px;font-size:11.5px',
              onClick: () => { state.refPhoto.img = null; renderCurrentPage(); },
            }, '移除参考图'),
          ]
        )
      )
    );

    // Right Inspector
    const nameInput = h('input', {
      type: 'text',
      class: 'text-box',
      style: 'flex:1;font-weight:600',
      maxlength: 40,
      value: ws.cat.name,
      placeholder: '角色名称',
    });
    nameInput.addEventListener('change', async () => {
      ws.cat.name = Array.from(nameInput.value.trim()).slice(0, 40).join('') || '未命名喵';
      try {
        state.workshop = await rpc('workshop_update_cat', { cat: ws.cat, push_undo: true });
      } catch (e) { toast(e.message); }
    });

    const skinPicker = h('select', { class: 'mac-select', title: '切换要编辑的角色' });
    state.skins.forEach((sk) => {
      const opt = h('option', { value: sk.index }, sk.name);
      if (ws.source_index === sk.index) opt.selected = true;
      skinPicker.append(opt);
    });
    skinPicker.addEventListener('change', async () => {
      state.workshop = await rpc('workshop_load', { index: Number(skinPicker.value) });
      renderCurrentPage();
    });

    const subTabs = h(
      'div',
      { class: 'segmented', style: 'width:100%;display:grid;grid-template-columns:repeat(4,1fr)' },
      [['paint', '3D 涂装'], ['shape', '造型比例'], ['layers3d', '花纹配饰'], ['json', 'JSON']].map(([id, label]) =>
        h('button', {
          type: 'button',
          class: state.wsTab === id ? 'active' : '',
          onClick: () => {
            state.wsTab = id;
            renderWorkshopInspector();
          },
        }, label)
      )
    );

    const inspector = h(
      'div',
      { class: 'ws-inspector' },
      h(
        'div',
        { class: 'ws-inspector-head' },
        h('div', { style: 'display:flex;gap:6px;align-items:center' }, skinPicker, nameInput),
        subTabs
      ),
      h('div', { id: 'wsInspectorBody', class: 'ws-inspector-body' })
    );

    const shell = h('div', { class: 'workshop-shell' }, stageCard, inspector);
    setTimeout(() => {
      renderWorkshopInspector();
      refreshWorkshopCanvas();
    }, 0);
    return [shell];
  }

  function updateWorkshopHistoryButtons() {
    const ws = state.workshop;
    if (!ws) return;
    const u = $('wsBtnUndo');
    const r = $('wsBtnRedo');
    if (u) u.disabled = !ws.can_undo;
    if (r) r.disabled = !ws.can_redo;
  }

  function wsMiniSlider(label, getVal, min, max, step, onEdit, onStart = null) {
    const range = h('input', { type: 'range', min, max, step });
    const num = h('input', { type: 'text', class: 'num-box', style: 'width:54px' });
    const sync = (v) => {
      range.value = String(v);
      if (document.activeElement !== num) num.value = formatNum(v, false);
    };
    sync(getVal());
    if (onStart) range.addEventListener('pointerdown', onStart);
    range.addEventListener('input', () => {
      const v = Math.round(Number(range.value) * 100) / 100;
      num.value = formatNum(v, false);
      onEdit(v, false);
    });
    num.addEventListener('focus', () => { if (onStart) onStart(); });
    num.addEventListener('change', () => {
      const parsed = parseCleanNumber(num.value);
      if (Number.isFinite(parsed)) {
        const v = clampVal(Math.round(parsed * 100) / 100, min, max);
        sync(v);
        onEdit(v, true);
      } else {
        sync(getVal());
      }
    });
    return h('div', { class: 'compact-row' }, h('span', {}, label), range, num);
  }

  function renderWorkshopInspector() {
    const box = $('wsInspectorBody');
    const ws = state.workshop;
    if (!box || !ws) return;
    box.replaceChildren();

    if (state.wsTab === 'paint') {
      // Brush settings
      const colorPicker = h('input', {
        type: 'color',
        value: state.brush.color,
        onInput: (e) => {
          state.brush.color = e.target.value;
          state.wsTool = 'brush';
        },
      });
      const swatchEls = SWATCHES.map((hex) =>
        h('button', {
          type: 'button',
          class: 'swatch' + (state.brush.color.toLowerCase() === hex ? ' active' : ''),
          style: `background:${hex}`,
          title: hex,
          onClick: () => {
            state.brush.color = hex;
            colorPicker.value = hex;
            if (state.wsTool !== 'brush' && state.wsTool !== 'erase') state.wsTool = 'brush';
            renderWorkshopInspector();
          },
        })
      );

      box.append(
        h('div', { class: 'ws-group-title' }, h('span', {}, '笔刷颜色与色板')),
        h('div', { class: 'swatches' }, h('label', { class: 'color-chip-input' }, colorPicker, h('span', {}, '自定义')), swatchEls),
        h('div', { class: 'ws-group-title' }, h('span', {}, '3D 画笔参数')),
        wsMiniSlider('笔刷大小', () => state.brush.radius, 0.5, 32, 0.5, (v) => { state.brush.radius = v; }),
        wsMiniSlider('边缘硬度', () => state.brush.hardness, 0, 0.95, 0.05, (v) => { state.brush.hardness = v; }),
        wsMiniSlider('笔刷浓度', () => state.brush.opacity, 0.05, 1.0, 0.05, (v) => { state.brush.opacity = v; }),
        h(
          'div',
          { style: 'display:flex;align-items:center;justify-content:space-between;padding:6px 0' },
          h('span', {}, '左右对称镜像绘制 (X-Mirror)'),
          (() => {
            const chk = h('input', { type: 'checkbox' });
            chk.checked = state.brush.mirror;
            chk.addEventListener('change', () => { state.brush.mirror = chk.checked; });
            return h('label', { class: 'switch' }, chk, h('span', { class: 'switch-track' }));
          })()
        )
      );

      // Multi-Layer Stack
      const addLayerBtn = h('button', {
        type: 'button',
        class: 'btn btn-quiet btn-sm',
        onClick: async () => {
          try {
            state.workshop = await rpc('workshop_layer_op', { op: 'add' });
            renderWorkshopInspector();
            updateWorkshopHistoryButtons();
          } catch (e) { toast(e.message); }
        },
      }, iconSvg('plus'), '新建图层');

      box.append(h('div', { class: 'ws-group-title' }, h('span', {}, `涂装图层（${ws.layers.length} / 16）`), addLayerBtn));

      const list = h('div', { class: 'layer-list' });
      [...ws.layers].reverse().forEach((layer) => {
        const isAct = layer.index === ws.active_layer;
        list.append(
          h(
            'div',
            {
              class: 'layer-row' + (isAct ? ' active' : ''),
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'select', index: layer.index });
                renderWorkshopInspector();
              },
            },
            h('button', {
              type: 'button',
              class: 'layer-eye',
              title: layer.visible ? '隐藏此层' : '显示此层',
              onClick: async (e) => {
                e.stopPropagation();
                state.workshop = await rpc('workshop_layer_op', { op: 'toggle', index: layer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, iconSvg(layer.visible ? 'eye' : 'eyeOff')),
            h('span', { class: 'layer-title' }, layer.name + (layer.empty ? '（空）' : '')),
            h('span', { style: 'font-size:11px;color:var(--text-secondary)' }, `${Math.round(layer.opacity * 100)}%`)
          )
        );
      });
      box.append(list);

      const curLayer = ws.layers[ws.active_layer];
      if (curLayer) {
        box.append(
          h('div', { class: 'ws-group-title' }, h('span', {}, `当前层设置：${curLayer.name}`)),
          wsMiniSlider(
            '图层透明度',
            () => curLayer.opacity,
            0,
            1,
            0.05,
            async (v) => {
              state.workshop = await rpc('workshop_layer_op', { op: 'opacity', index: curLayer.index, opacity: v });
              refreshWorkshopCanvas();
            },
            () => rpc('workshop_snapshot')
          ),
          h(
            'div',
            { style: 'display:flex;flex-wrap:wrap;gap:5px;margin-top:6px' },
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm',
              onClick: async () => {
                const n = prompt('重命名图层：', curLayer.name);
                if (n && n.trim()) {
                  state.workshop = await rpc('workshop_layer_op', { op: 'rename', index: curLayer.index, name: n });
                  renderWorkshopInspector();
                }
              },
            }, '重命名'),
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm',
              disabled: curLayer.index + 1 >= ws.layers.length,
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'move_up', index: curLayer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, iconSvg('up'), '上移'),
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm',
              disabled: curLayer.index === 0,
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'move_down', index: curLayer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, iconSvg('down'), '下移'),
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm',
              disabled: curLayer.index === 0,
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'merge_down', index: curLayer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, '向下合并'),
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm',
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'clear', index: curLayer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, '清空本层'),
            h('button', {
              type: 'button', class: 'btn btn-quiet btn-sm btn-danger',
              disabled: ws.layers.length <= 1,
              onClick: async () => {
                state.workshop = await rpc('workshop_layer_op', { op: 'delete', index: curLayer.index });
                renderWorkshopInspector();
                refreshWorkshopCanvas();
              },
            }, '删除层')
          )
        );
      }
    } else if (state.wsTab === 'shape') {
      const cat = ws.cat;
      const syncCat = async (pushUndo = false) => {
        try {
          state.workshop = await rpc('workshop_update_cat', { cat, push_undo: pushUndo });
          updateWorkshopHistoryButtons();
          refreshWorkshopCanvas();
        } catch (e) { toast(e.message); }
      };
      const snapStart = () => { rpc('workshop_snapshot').then(() => updateWorkshopHistoryButtons()); };

      const colorChip = (key, title) => {
        const inp = h('input', {
          type: 'color',
          value: cat[key] || '#ffffff',
          onPointerDown: snapStart,
          onInput: (e) => { cat[key] = e.target.value; syncCat(false); },
        });
        return h('label', { class: 'color-chip-input' }, inp, h('span', {}, title));
      };

      const styleSel = h('select', { class: 'mac-select' });
      [['classic', '通用骨架 (Classic)'], ['black', '小黑喵骨架 (Black)'], ['columbia', '哥伦比亚长发 (Columbia)'], ['sesame', '芝麻酥圆润 (Sesame)']].forEach(([v, l]) => {
        const o = h('option', { value: v }, l);
        if (cat.style === v) o.selected = true;
        styleSel.append(o);
      });
      styleSel.addEventListener('change', () => { cat.style = styleSel.value; syncCat(true); renderWorkshopInspector(); });

      const earSel = h('select', { class: 'mac-select' });
      [['pointed', '尖耳'], ['round', '圆耳'], ['folded', '折耳']].forEach(([v, l]) => {
        const o = h('option', { value: v }, l);
        if (cat.ear_shape === v) o.selected = true;
        earSel.append(o);
      });
      earSel.addEventListener('change', () => { cat.ear_shape = earSel.value; syncCat(true); });

      box.append(
        h('div', { class: 'ws-group-title' }, h('span', {}, '骨架风格与基础配色')),
        h('div', { style: 'display:flex;justify-content:space-between;align-items:center;margin-bottom:6px' }, h('span', {}, '角色基底骨架'), styleSel),
        h(
          'div',
          { style: 'display:flex;flex-wrap:wrap;gap:6px' },
          colorChip('fur', '毛色'),
          colorChip('eye', '眼色'),
          colorChip('edge', '描边'),
          cat.style === 'columbia' && colorChip('hair', '发色'),
          cat.style === 'columbia' && colorChip('accent', '发尾渐变')
        ),
        wsMiniSlider('指针缩放', () => cat.cursor_scale, 0.75, 1.0, 0.01, (v) => { cat.cursor_scale = v; syncCat(false); }, snapStart),
        h('div', { class: 'ws-group-title' }, h('span', {}, '可选局部配色')),
        ...[['pupil', '瞳孔', '#18141c'], ['shine', '高光', '#fff8ee'], ['socks', '爪尖袜套', '#fff5e3'], ['inner', '耳内绒毛', '#f6a6a6'], ['tip', '尾尖毛色', '#fff5e3']].map(([k, title, defHex]) => {
          const chk = h('input', { type: 'checkbox' });
          chk.checked = cat[k] != null;
          chk.addEventListener('change', () => {
            cat[k] = chk.checked ? defHex : null;
            syncCat(true);
            renderWorkshopInspector();
          });
          return h(
            'div',
            { style: 'display:flex;align-items:center;justify-content:space-between;padding:3px 0' },
            h('label', { style: 'display:flex;align-items:center;gap:6px;cursor:pointer' }, chk, h('span', {}, title)),
            cat[k] != null && colorChip(k, cat[k])
          );
        }),
        h('div', { class: 'ws-group-title' }, h('span', {}, '头部与五官')),
        wsMiniSlider('头部宽度', () => cat.head[0], 11, 33, 0.1, (v) => { cat.head[0] = v; syncCat(false); }, snapStart),
        wsMiniSlider('头部高度', () => cat.head[1], 9, 27, 0.1, (v) => { cat.head[1] = v; syncCat(false); }, snapStart),
        wsMiniSlider('头部深度', () => cat.head[2], 9, 30, 0.1, (v) => { cat.head[2] = v; syncCat(false); }, snapStart),
        wsMiniSlider('眼距偏移', () => cat.eyes[0], 2, 18, 0.05, (v) => { cat.eyes[0] = v; syncCat(false); }, snapStart),
        wsMiniSlider('眼睛高低', () => cat.eyes[1], -10, 14, 0.05, (v) => { cat.eyes[1] = v; syncCat(false); }, snapStart),
        wsMiniSlider('眼睛大小', () => cat.eyes[2], 0.8, 13, 0.05, (v) => { cat.eyes[2] = v; syncCat(false); }, snapStart),
        wsMiniSlider('眼线粗细', () => cat.eyes[3], 0.3, 6, 0.05, (v) => { cat.eyes[3] = v; syncCat(false); }, snapStart),
        h('div', { class: 'ws-group-title' }, h('span', {}, '耳朵造型'), earSel),
        wsMiniSlider('耳根横向', () => cat.ear[0], 2, 25, 0.1, (v) => { cat.ear[0] = v; syncCat(false); }, snapStart),
        wsMiniSlider('耳根高度', () => cat.ear[1], -5, 24, 0.1, (v) => { cat.ear[1] = v; syncCat(false); }, snapStart),
        wsMiniSlider('耳根半宽', () => cat.ear[2], 1, 13, 0.1, (v) => { cat.ear[2] = v; syncCat(false); }, snapStart),
        wsMiniSlider('耳尖外扩', () => cat.ear[3], 0, 34, 0.1, (v) => { cat.ear[3] = v; syncCat(false); }, snapStart),
        wsMiniSlider('耳尖高度', () => cat.ear[4], 6, 38, 0.1, (v) => { cat.ear[4] = v; syncCat(false); }, snapStart),
        wsMiniSlider('耳廓圆润', () => cat.ear[5], 0.3, 8, 0.05, (v) => { cat.ear[5] = v; syncCat(false); }, snapStart),
        h('div', { class: 'ws-group-title' }, h('span', {}, '躯干、四肢与尾巴')),
        wsMiniSlider('臀围半径', () => cat.body[0], 8, 25, 0.1, (v) => { cat.body[0] = v; syncCat(false); }, snapStart),
        wsMiniSlider('胸围半径', () => cat.body[1], 8, 25, 0.1, (v) => { cat.body[1] = v; syncCat(false); }, snapStart),
        wsMiniSlider('身高比例', () => cat.height, 0.65, 1.4, 0.01, (v) => { cat.height = v; syncCat(false); }, snapStart),
        wsMiniSlider('腿部粗细', () => cat.leg, 0.55, 1.65, 0.01, (v) => { cat.leg = v; syncCat(false); }, snapStart),
        wsMiniSlider('爪子大小', () => cat.paw, 0.55, 1.75, 0.01, (v) => { cat.paw = v; syncCat(false); }, snapStart),
        wsMiniSlider('尾巴长度', () => cat.tail[0], 0, 90, 0.5, (v) => { cat.tail[0] = v; syncCat(false); }, snapStart),
        wsMiniSlider('尾根粗细', () => cat.tail[1], 0.5, 10, 0.05, (v) => { cat.tail[1] = v; syncCat(false); }, snapStart),
        wsMiniSlider('尾尖粗细', () => cat.tail[2], 0.5, 10, 0.05, (v) => { cat.tail[2] = v; syncCat(false); }, snapStart)
      );
    } else if (state.wsTab === 'layers3d') {
      const cat = ws.cat;
      const kind = state.wsLayerKind;
      const list = cat[kind];
      state.wsSelected3d[kind] = clampVal(state.wsSelected3d[kind] || 0, 0, Math.max(0, list.length - 1));
      const curIdx = state.wsSelected3d[kind];
      const item = list[curIdx] || null;
      const snapStart = () => { rpc('workshop_snapshot').then(() => updateWorkshopHistoryButtons()); };
      const syncCat = async (pushUndo = false) => {
        state.workshop = await rpc('workshop_update_cat', { cat, push_undo: pushUndo });
        updateWorkshopHistoryButtons();
        refreshWorkshopCanvas();
      };

      const switchSeg = h(
        'div',
        { class: 'segmented', style: 'margin-bottom:8px' },
        [['marks', `椭球花纹 (${cat.marks.length})`], ['parts', `立体配饰 (${cat.parts.length})`]].map(([id, label]) =>
          h('button', {
            type: 'button',
            class: kind === id ? 'active' : '',
            onClick: () => { state.wsLayerKind = id; renderWorkshopInspector(); },
          }, label)
        )
      );

      const addPreset = async (preset) => {
        try {
          state.workshop = await rpc('workshop_add_preset', { kind: preset });
          const targetKind = preset === 'mark' ? 'marks' : 'parts';
          state.wsLayerKind = targetKind;
          state.wsSelected3d[targetKind] = state.workshop.cat[targetKind].length - 1;
          renderWorkshopInspector();
          refreshWorkshopCanvas();
        } catch (e) { toast(e.message); }
      };

      box.append(
        switchSeg,
        h(
          'div',
          { style: 'display:flex;flex-wrap:wrap;gap:5px;margin-bottom:8px' },
          kind === 'marks'
            ? h('button', { type: 'button', class: 'btn btn-quiet btn-sm', onClick: () => addPreset('mark') }, iconSvg('plus'), '新建椭球花纹')
            : [
                h('button', { type: 'button', class: 'btn btn-quiet btn-sm', onClick: () => addPreset('part') }, iconSvg('plus'), '新建配饰'),
                h('button', { type: 'button', class: 'btn btn-quiet btn-sm', onClick: () => addPreset('bowtie') }, iconSvg('plus'), '蝴蝶结'),
                h('button', { type: 'button', class: 'btn btn-quiet btn-sm', onClick: () => addPreset('collar') }, iconSvg('plus'), '铃铛项圈'),
              ]
        )
      );

      if (!list.length) {
        box.append(h('p', { class: 'section-foot' }, kind === 'marks' ? '暂无椭球花纹（也可直接在“3D 涂装”标签页用画笔手绘任意图案）。' : '暂无立体配饰，点击上方按钮添加。'));
      } else {
        const listEl = h('div', { class: 'layer-list', style: 'max-height:132px;overflow-y:auto' });
        list.forEach((entry, i) => {
          listEl.append(
            h(
              'div',
              {
                class: 'layer-row' + (i === curIdx ? ' active' : ''),
                onClick: () => { state.wsSelected3d[kind] = i; renderWorkshopInspector(); },
              },
              h('span', { class: 'swatch', style: `width:14px;height:14px;background:${entry.color}` }),
              h('span', { class: 'layer-title' }, `${kind === 'marks' ? '花纹' : '配饰'} ${i + 1}`),
              h('span', { style: 'font-size:11px;color:var(--text-secondary)' }, BONES[entry.bone] || entry.bone)
            )
          );
        });
        box.append(listEl);

        if (item) {
          item.rotate = item.rotate || [0, 0, 0];
          const boneSel = h('select', { class: 'mac-select' });
          Object.entries(BONES).forEach(([bk, bl]) => {
            const o = h('option', { value: bk }, bl);
            if (item.bone === bk) o.selected = true;
            boneSel.append(o);
          });
          boneSel.addEventListener('change', () => { item.bone = boneSel.value; syncCat(true); renderWorkshopInspector(); });

          const colInp = h('input', {
            type: 'color',
            value: item.color,
            onPointerDown: snapStart,
            onInput: (e) => { item.color = e.target.value; syncCat(false); },
          });

          box.append(
            h('div', { class: 'ws-group-title' }, h('span', {}, '附着骨骼与颜色（选“移动”可在画布拖动）')),
            h(
              'div',
              { style: 'display:flex;gap:6px;align-items:center;margin-bottom:6px' },
              boneSel,
              h('label', { class: 'color-chip-input' }, colInp, h('span', {}, '颜色')),
              h('button', {
                type: 'button', class: 'btn btn-soft', style: 'padding:3px 7px;font-size:11.5px',
                onClick: () => {
                  const cp = structuredClone(item);
                  cp.at[0] += 2;
                  list.push(cp);
                  state.wsSelected3d[kind] = list.length - 1;
                  syncCat(true);
                  renderWorkshopInspector();
                },
              }, '复制'),
              h('button', {
                type: 'button', class: 'btn btn-danger', style: 'padding:3px 7px;font-size:11.5px',
                onClick: () => {
                  list.splice(curIdx, 1);
                  syncCat(true);
                  renderWorkshopInspector();
                },
              }, '删除')
            ),
            wsMiniSlider('左右 X', () => item.at[0], -50, 50, 0.2, (v) => { item.at[0] = v; syncCat(false); }, snapStart),
            wsMiniSlider('上下 Y', () => item.at[1], -50, 50, 0.2, (v) => { item.at[1] = v; syncCat(false); }, snapStart),
            wsMiniSlider('前后 Z', () => item.at[2], -50, 50, 0.2, (v) => { item.at[2] = v; syncCat(false); }, snapStart),
            wsMiniSlider('半径宽', () => item.r[0], 0.2, 40, 0.1, (v) => { item.r[0] = v; syncCat(false); }, snapStart),
            wsMiniSlider('半径高', () => item.r[1], 0.2, 40, 0.1, (v) => { item.r[1] = v; syncCat(false); }, snapStart),
            wsMiniSlider('半径深', () => item.r[2], 0.2, 40, 0.1, (v) => { item.r[2] = v; syncCat(false); }, snapStart),
            wsMiniSlider('旋转 X°', () => item.rotate[0], -180, 180, 1, (v) => { item.rotate[0] = v; syncCat(false); }, snapStart),
            wsMiniSlider('旋转 Y°', () => item.rotate[1], -180, 180, 1, (v) => { item.rotate[1] = v; syncCat(false); }, snapStart),
            wsMiniSlider('旋转 Z°', () => item.rotate[2], -180, 180, 1, (v) => { item.rotate[2] = v; syncCat(false); }, snapStart)
          );
        }
      }
    } else if (state.wsTab === 'json') {
      const area = h('textarea', { class: 'json-editor', spellcheck: 'false' }, '正在读取角色 JSON…');
      rpc('workshop_get_json').then((r) => { area.value = r.json; });
      box.append(
        h('div', { class: 'ws-group-title' }, h('span', {}, '角色完整 JSON（含 RLE 压缩的 3D 涂装图层）')),
        area,
        h(
          'div',
          { style: 'display:flex;gap:6px;margin-top:8px' },
          h('button', {
            type: 'button',
            class: 'btn btn-primary',
            onClick: async () => {
              try {
                state.workshop = await rpc('workshop_set_json', { json: area.value });
                toast('已解析并应用 JSON 造型');
                refreshWorkshopCanvas();
              } catch (e) { toast(e.message); }
            },
          }, '应用 JSON 到预览')
        )
      );
    }

    // Bottom persistent save bar inside inspector
    box.append(
      h(
        'div',
        { style: 'border-top:1px solid var(--line-subtle);margin-top:14px;padding-top:12px;display:grid;gap:6px' },
        h('button', {
          type: 'button',
          class: 'btn btn-ink',
          style: 'width:100%;padding:7.5px 12px',
          onClick: async () => {
            try {
              const res = await rpc('workshop_save', { as_new: false });
              state.skins = res.skins;
              state.skinRev = res.skin_rev;
              state.settings = res.settings;
              state.workshop = res.workshop;
              updateSidebarHeader();
              toast(`已保存「${state.settings.skin}」并同步到桌面猫`);
            } catch (e) { toast(e.message); }
          },
        }, '保存角色并应用到桌面'),
        h(
          'div',
          { style: 'display:grid;grid-template-columns:1fr 1fr;gap:6px' },
          h('button', {
            type: 'button',
            class: 'btn btn-quiet',
            onClick: async () => {
              try {
                const res = await rpc('workshop_save', { as_new: true });
                state.skins = res.skins;
                state.skinRev = res.skin_rev;
                state.settings = res.settings;
                state.workshop = res.workshop;
                updateSidebarHeader();
                renderCurrentPage();
                toast(`已另存为新角色「${state.settings.skin}」`);
              } catch (e) { toast(e.message); }
            },
          }, '另存为新角色'),
          h('button', {
            type: 'button',
            class: 'btn btn-quiet',
            onClick: async () => {
              try {
                const res = await rpc('skin_export_json', {});
                const blob = new Blob([res.json], { type: 'application/json' });
                const a = document.createElement('a');
                a.href = URL.createObjectURL(blob);
                a.download = res.file_name;
                a.click();
                setTimeout(() => URL.revokeObjectURL(a.href), 5000);
              } catch (e) { toast(e.message); }
            },
          }, '导出 .json 文件')
        )
      )
    );
  }

  // Toy examples share the existing player, scrubber, and skin selection.
  const TOY_ACTIONS = [
    ['推球', '前爪轮流推球向前走', 'push', 122],
    ['拍球', '前爪碰到球面时将球拍开', 'bat', 83],
    ['追球', '转身追上滚动的玩具', 'chase', 115],
    ['飞扑', '压低身体后蹬地扑向玩具', 'pounce', 163],
    ['扑球落地', '小球用双爪按，能托住肚子的球可以趴抱，太大的球会被撞开', 'hug', 158],
    ['颠球', '抬起前爪把球颠向空中', 'toss', 116],
  ];

  function galleryTiming() {
    const {toys, clip} = state.gallery;
    if (!toys) return state.clips[clip] || [32, 2];
    const frames = TOY_ACTIONS[clip][3];
    return [frames, frames / 60];
  }

  let pointerCycleTimer = 0;

  async function renderGalleryFrame() {
    const cvs = $('galleryCanvas');
    if (trial || !cvs || state.gallery.loadingFrame) return;
    const { skin, clip, frame, toys } = state.gallery;
    const id = toys ? 'toy-' + TOY_ACTIONS[clip][2] : clip;
    const rev = skin === 'workshop' ? (state.workshop?.rev || 0) : state.skinRev;
    state.gallery.loadingFrame = true;
    try {
      const buf = await fetchRgba(`/api/gallery/frame?skin=${encodeURIComponent(skin)}&clip=${id}&frame=${frame}&rev=${rev}`);
      if (!cvs.isConnected || state.gallery.toys !== toys || state.gallery.clip !== clip || state.gallery.skin !== skin ||
          (!state.gallery.playing && state.gallery.frame !== frame)) return;
      paintRgbaCanvas(cvs, buf, 288);
      const bar = $('galleryScrub');
      const [count] = galleryTiming();
      if (bar) {
        bar.max = String(count - 1);
        bar.value = String(frame);
      }
      const counter = $('galleryCounter');
      if (counter) counter.textContent = `${String(frame + 1).padStart(2, '0')} / ${String(count).padStart(2, '0')}`;
    } catch {
      /* ignore */
    } finally {
      state.gallery.loadingFrame = false;
      // Coalesce requests during a slow frame or scrub to the newest target.
      if (state.page === 'playground' && (state.gallery.frame !== frame ||
          state.gallery.toys !== toys || state.gallery.clip !== clip || state.gallery.skin !== skin || !cvs.isConnected)) {
        renderGalleryFrame();
      }
    }
  }

  function syncPlayBtnLabel(btn, playing) {
    if (!btn) return;
    btn.replaceChildren(iconSvg(playing ? 'pause' : 'play'), document.createTextNode(playing ? '暂停' : '播放'));
  }

  function buildPlaygroundPage() {
    clearInterval(pointerCycleTimer);
    pointerCycleTimer = 0;

    const categories = h('div', {class:'segmented clip-category', role:'group', 'aria-label':'动作分类'});
    for (const [toys, label] of [[false, '标准动作'], [true, '玩球动作']]) {
      const active = state.gallery.toys === toys;
      categories.append(h('button', {
        type:'button', class:active ? 'active' : '', 'aria-pressed':String(active),
        onClick:() => {
          if (active) return;
          Object.assign(state.gallery, {toys, clip:0, frame:0, lastTick:0, subClock:0});
          renderCurrentPage();
        },
      }, label));
    }
    const actions = state.gallery.toys
      ? TOY_ACTIONS.map(([title, description]) => [title, description])
      : GALLERY_ACTIONS;
    const skinSel = h('select', { class:'mac-select', 'aria-label':'预览角色' });
    state.skins.forEach((sk) => {
      const opt = h('option', { value: String(sk.index) }, sk.name);
      if (state.gallery.skin === String(sk.index)) opt.selected = true;
      skinSel.append(opt);
    });
    const wsOpt = h('option', { value: 'workshop' }, `当前工坊编辑中（${state.workshop?.cat?.name || '猫咪'}）`);
    if (state.gallery.skin === 'workshop') wsOpt.selected = true;
    skinSel.append(wsOpt);
    skinSel.addEventListener('change', () => {
      state.gallery.skin = skinSel.value;
      state.gallery.frame = 0;
      state.gallery.subClock = 0;
      renderGalleryFrame();
    });

    const listEl = h('div', { class: 'gallery-list' });
    actions.forEach(([title], idx) => {
      listEl.append(
        h(
          'button',
          {
            type: 'button',
            class: 'gallery-item' + (state.gallery.clip === idx ? ' active' : ''),
            onClick: () => {
              state.gallery.clip = idx;
              state.gallery.frame = 0;
              state.gallery.subClock = 0;
              state.gallery.lastTick = 0;
              renderCurrentPage();
            },
          },
          h('span', { style: 'opacity:0.6;font-variant-numeric:tabular-nums' }, String(idx + 1).padStart(2, '0')),
          h('span', { style: 'font-weight:520' }, title)
        )
      );
    });

    const [clipFrames, clipSec] = galleryTiming();
    const [actTitle, actDesc] = actions[state.gallery.clip];

    const scrub = h('input', {
      id: 'galleryScrub',
      type: 'range',
      min: 0,
      max: Math.max(0, clipFrames - 1),
      step: 1,
      value: state.gallery.frame,
      style: 'width:100%',
      onInput: (e) => {
        state.gallery.playing = false;
        state.gallery.frame = Number(e.target.value);
        state.gallery.subClock = 0;
        syncPlayBtnLabel($('btnGalleryPlay'), false);
        renderGalleryFrame();
      },
    });

    const stepFrame = (delta) => {
      state.gallery.playing = false;
      state.gallery.frame = (state.gallery.frame + delta + clipFrames) % clipFrames;
      state.gallery.subClock = 0;
      syncPlayBtnLabel($('btnGalleryPlay'), false);
      renderGalleryFrame();
    };

    const rateSel = h('select', { class: 'mac-select' });
    [[0.25, '0.25× 慢放'], [0.5, '0.5×'], [1.0, '1× 原速']].forEach(([v, l]) => {
      const o = h('option', { value: v }, l);
      if (state.gallery.rate === v) o.selected = true;
      rateSel.append(o);
    });
    rateSel.addEventListener('change', () => { state.gallery.rate = Number(rateSel.value); });

    const playBtn = h('button', {
      id: 'btnGalleryPlay',
      type: 'button',
      class: 'btn btn-ink',
      onClick: (e) => {
        state.gallery.playing = !state.gallery.playing;
        state.gallery.lastTick = 0;
        syncPlayBtnLabel(e.currentTarget, state.gallery.playing);
        syncGalleryPlayback();
      },
    });
    syncPlayBtnLabel(playBtn, state.gallery.playing);

    const galleryBlock = h(
      'div',
      { class: 'section-block' },
      h('div', { class: 'section-title' }, categories, skinSel),
      h(
        'div',
        { class: 'surface-panel' },
        h(
          'div',
          { class: 'gallery-layout' },
          listEl,
          h(
            'div',
            { class: 'gallery-player' },
            h('canvas', { id: 'galleryCanvas', width: 288, height: 288 }),
            scrub,
            h(
              'div',
              { style: 'display:flex;align-items:center;gap:6px;width:100%' },
              playBtn,
              h('button', { type: 'button', class: 'btn btn-quiet', onClick: () => stepFrame(-1) }, '上一帧'),
              h('button', { type: 'button', class: 'btn btn-quiet', onClick: () => stepFrame(1) }, '下一帧'),
              rateSel,
              h('span', { id: 'galleryCounter', style: 'margin-left:auto;font-variant-numeric:tabular-nums;color:var(--text-secondary)' }, `${String(state.gallery.frame + 1).padStart(2, '0')} / ${String(clipFrames).padStart(2, '0')}`)
            ),
            h(
              'div',
              { style: 'width:100%;padding-top:6px;border-top:1px solid var(--line-subtle)' },
              h('div', { style: 'font-weight:620;font-size:13.5px' }, `${actTitle}（${clipFrames} 帧 · ${Number(clipSec.toFixed(2))} 秒）`),
              h('div', { style: 'font-size:12px;color:var(--text-secondary);margin-top:2px' }, actDesc)
            )
          )
        )
      )
    );

    // 2. 12-Cursor + Text Selection + Drag-and-Drop Live Test Bench
    let curMark = 0;
    const stateOut = h('span', { style: 'position:absolute;left:14px;top:10px;font-size:12px;color:var(--text-primary);font-weight:600' }, '01 / 12 · 普通');
    const eventOut = h('span', { style: 'position:absolute;right:14px;bottom:10px;font-size:12px;color:var(--text-secondary);font-variant-numeric:tabular-nums' }, '在此区域移动、按住、拖动或滚动测试桌面猫反应');
    const pStage = h('div', { class: 'pg-pointer-stage' }, stateOut, h('span', { style: 'color:var(--text-secondary)' }, '把鼠标停在此测试区观察桌面猫与指针衔接'), eventOut);

    let heldStart = null;
    pStage.addEventListener('pointerdown', (e) => {
      pStage.setPointerCapture(e.pointerId);
      heldStart = [e.clientX, e.clientY, e.timeStamp];
      eventOut.textContent = '按下保持中…';
    });
    pStage.addEventListener('pointermove', (e) => {
      if (heldStart) {
        const d = Math.round(Math.hypot(e.clientX - heldStart[0], e.clientY - heldStart[1]));
        eventOut.textContent = `按住拖动 ${d} px`;
      }
    });
    pStage.addEventListener('pointerup', (e) => {
      if (heldStart) {
        eventOut.textContent = `松开（按住 ${Math.round(e.timeStamp - heldStart[2])} ms）`;
        heldStart = null;
      }
    });
    pStage.addEventListener('wheel', (e) => {
      e.preventDefault();
      eventOut.textContent = `${e.deltaY < 0 ? '向上滚动' : '向下滚动'} ${Math.round(Math.abs(e.deltaY || e.deltaX))}`;
    }, { passive: false });

    const pGrid = h('div', { class: 'pg-pointer-grid' });
    const selectMark = (idx) => {
      curMark = idx;
      pStage.style.cursor = POINTER_MARKS[idx][1];
      stateOut.textContent = `${String(idx + 1).padStart(2, '0')} / 12 · ${POINTER_MARKS[idx][0]}`;
      Array.from(pGrid.children).forEach((b, i) => b.classList.toggle('btn-ink', i === idx));
    };
    POINTER_MARKS.forEach(([name, css], i) => {
      pGrid.append(
        h('button', {
          type: 'button',
          class: 'btn' + (i === 0 ? ' btn-ink' : ''),
          style: `cursor:${css};padding:5px 4px;font-size:12px`,
          onClick: () => {
            if (pointerCycleTimer) {
              clearInterval(pointerCycleTimer);
              pointerCycleTimer = 0;
              cycleBtn.textContent = '自动轮播 12 种指针';
            }
            selectMark(i);
          },
        }, name)
      );
    });

    const cycleBtn = h('button', {
      type: 'button',
      class: 'btn btn-quiet btn-sm',
      onClick: () => {
        if (pointerCycleTimer) {
          clearInterval(pointerCycleTimer);
          pointerCycleTimer = 0;
          cycleBtn.textContent = '自动轮播 12 种指针';
          return;
        }
        selectMark(0);
        cycleBtn.textContent = '停止轮播';
        pointerCycleTimer = setInterval(() => {
          if (curMark >= POINTER_MARKS.length - 1) {
            clearInterval(pointerCycleTimer);
            pointerCycleTimer = 0;
            cycleBtn.textContent = '自动轮播 12 种指针';
            selectMark(0);
          } else {
            selectMark(curMark + 1);
          }
        }, 2000);
      },
    }, '自动轮播 12 种指针');

    const dragCard = h('div', { class: 'pg-drag-card' }, '按住拖动卡片');
    const dropZone = h('div', { class: 'pg-drop-zone' }, '拖入右侧虚线框，或从系统文件管理器拖入文件测试避让');
    let cardDrag = null;
    const insideDrop = (e) => {
      const r = dropZone.getBoundingClientRect();
      return e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
    };
    dragCard.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      cardDrag = { x: e.clientX, y: e.clientY, id: e.pointerId };
      dragCard.setPointerCapture(e.pointerId);
      dropZone.textContent = '松手放到这里…';
    });
    dragCard.addEventListener('pointermove', (e) => {
      if (!cardDrag || e.pointerId !== cardDrag.id) return;
      dragCard.style.transform = `translate(${e.clientX - cardDrag.x}px, ${e.clientY - cardDrag.y}px)`;
      dropZone.classList.toggle('over', insideDrop(e));
    });
    dragCard.addEventListener('pointerup', (e) => {
      if (cardDrag && insideDrop(e)) dropZone.textContent = '已放入卡片，观察松手回弹与停留';
      dragCard.style.transform = '';
      dropZone.classList.remove('over');
      cardDrag = null;
    });
    dragCard.addEventListener('lostpointercapture', () => {
      dragCard.style.transform = '';
      dropZone.classList.remove('over');
      cardDrag = null;
    });
    dropZone.addEventListener('dragover', (e) => {
      e.preventDefault();
      e.dataTransfer.dropEffect = 'copy';
      dropZone.classList.add('over');
    });
    dropZone.addEventListener('dragleave', () => dropZone.classList.remove('over'));
    dropZone.addEventListener('drop', (e) => {
      e.preventDefault();
      dropZone.classList.remove('over');
      const n = e.dataTransfer.files.length;
      dropZone.textContent = n ? `已识别 ${n} 个拖入文件（仅本地计数，不读取文件）` : '已收到拖放内容';
    });

    const pointerBlock = h(
      'div',
      { class: 'section-block' },
      h('div', { class: 'section-title' }, h('span', {}, '12 种桌面指针、文本划词与拖放实测'), cycleBtn),
      h(
        'div',
        { class: 'surface-panel' },
        pStage,
        pGrid,
        h(
          'div',
          { style: 'border-top:1px solid var(--line-subtle);padding:12px 14px 4px;display:flex;flex-direction:column;gap:7px' },
          h('span', { class: 'row-title' }, '中文输入与跨框划词测试（按住左键选字并拖出输入框观察避让）'),
          h('input', {
            type: 'text',
            class: 'text-box',
            style: 'width:100%;padding:8px 10px;background:var(--bg-pane)',
            spellcheck: 'false',
            value: '小猫正在打盹，试着用鼠标左键从这句话里划选几个字并拖出输入框边界。',
          })
        ),
        h('div', { class: 'pg-drop-row' }, dragCard, dropZone)
      )
    );

    setTimeout(() => {
      if (!listEl.isConnected) return;
      const selected = listEl.querySelector('.active');
      if (selected) listEl.scrollTop = selected.offsetTop - listEl.offsetTop - (listEl.clientHeight - selected.clientHeight) / 2;
      renderGalleryFrame();
      syncGalleryPlayback();
    }, 0);
    return [h('div', { class: 'playground-wrap' }, galleryBlock, pointerBlock)];
  }

  let galleryRAF = 0;
  function syncGalleryPlayback() {
    if (galleryRAF) cancelAnimationFrame(galleryRAF);
    galleryRAF = 0;
    state.gallery.lastTick = 0;
    if (!trial && state.page === 'playground' && state.gallery.playing && !document.hidden && $('galleryCanvas')) {
      galleryRAF = requestAnimationFrame(galleryAnimationLoop);
    }
  }

  function galleryAnimationLoop(now) {
    const g = state.gallery;
    galleryRAF = 0;
    if (trial || state.page !== 'playground' || !g.playing || document.hidden || !$('galleryCanvas')) return;
    const [count, duration] = galleryTiming();
    const frameDur = duration / count;
    if (g.lastTick > 0) {
      g.subClock += Math.min(0.08, (now - g.lastTick) / 1000) * g.rate;
      const steps = Math.floor(g.subClock / frameDur);
      if (steps > 0) {
        g.subClock -= steps * frameDur;
        g.frame = (g.frame + steps) % count;
        renderGalleryFrame();
      }
    }
    g.lastTick = now;
    galleryRAF = requestAnimationFrame(galleryAnimationLoop);
  }
  document.addEventListener('visibilitychange', syncGalleryPlayback);

  // The desktop host owns the release source, download URL and output path.
  let update = { phase: 'idle' };
  let updateTimer = 0;
  let updateRequest = 0;

  function displayUpdateInfo() {
    const badge = $('updateBadge');
    badge.hidden = !update.latest;
    document.querySelectorAll('.update-dot').forEach(dot=>{dot.hidden=!update.latest;});
    badge.textContent = update.phase === 'ready' ? '已下载' : update.latest || '';
    const card = $('updateStatus');
    if (!card) return;
    const { phase, latest, total, received, error } = update;
    const progress = total ? Math.min(100, Math.floor(100 * received / total)) : 0;
    const canInstall = update.can_install;
    const platform = state.platform === 'macos' ? 'macOS 通用版' : 'Windows x64 便携版';
    const current = '当前版本 v' + state.version + ' · ' + platform;
    const size = (bytes) => (bytes / 1048576).toFixed(1) + ' MB';
    const titles = {
      idle:'检查新版本', checking:'正在检查更新…', current:'已是最新版本',
      available:'发现新版本 ' + latest, downloading:'正在下载 ' + latest,
      ready:'更新包已校验', installing:'正在安装 ' + latest, error:latest ? '更新未完成' : '检查失败',
    };
    const detail = {
      idle:current, checking:'正在查询 GitHub Releases，请稍候。', current,
      available:'从 v' + state.version + ' 更新到 ' + latest + ' · ' + platform + ' · ' + size(total),
      downloading:size(received) + ' / ' + size(total) + ' · ' + progress + '%',
      ready:update.file + ' · SHA-256 校验通过',
      installing:'正在验证新版程序。通过后将自动退出并重新启动喵步。',
      error,
    };
    const control = (text, cmd, primary = false) => h('button', {
      class:'btn ' + (primary ? 'btn-ink' : 'btn-quiet'), type:'button',
      onClick: () => performUpdate(cmd),
    }, text);
    const actions = [];
    const busy = ['downloading','checking','installing'].includes(phase);
    if (!busy) {
      if (canInstall && latest) {
        const label = update.saved ? '安装并重启' : (phase === 'error' ? '重试更新' : '下载并安装');
        actions.push(control(label, 'install_update', true));
        if (state.platform === 'macos' && !update.saved) {
          actions.push(control('仅下载', 'download_update'));
        }
      } else if (latest && ['available','error'].includes(phase)) {
        actions.push(control(phase === 'error' ? '重试下载' : '下载更新', 'download_update', true));
      }
      if (update.saved) actions.push(control('打开所在文件夹', 'show_update', !actions.length));
      actions.push(control(phase === 'error' ? '重新检查' : '检查更新', 'check_update', !actions.length));
    }
    card.replaceChildren(
      h('h2', {}, titles[phase]),
      h('p', {class:'update-desc'}, detail[phase]),
      ...(phase === 'downloading' ? [h('progress', { value:progress, max:100, 'aria-label':'下载进度' })] : []),
      ...(phase === 'ready' && !canInstall ? [h('p', {class:'update-hint'},
        '退出喵步，解压后将新版应用拖到“应用程序”替换旧版。')] : []),
      ...(actions.length ? [h('div', {class:'update-buttons'}, ...actions)] : [])
    );
  }

  async function performUpdate(cmd = 'update_status') {
    const request = ++updateRequest;
    clearTimeout(updateTimer);
    try {
      if (cmd === 'install_update') {
        document.activeElement?.blur();
        if (pendingSave) scheduleSave(true);
        await saveQueue;
      }
      const next = await rpc(cmd);
      if (!next) return;
      // Focus and native menu events may arrive together. The first
      // response owns the one-shot request to navigate to this page.
      if (next.open) $('updatesNav').click();
      if (request !== updateRequest) return;
      const previous = JSON.stringify(update);
      update = next;
      if (previous !== JSON.stringify(next)) displayUpdateInfo();
    } catch (e) {
      if (cmd !== 'update_status') toast(e.message);
    } finally {
      if (request === updateRequest) {
        const active = ['checking','downloading','installing'].includes(update.phase);
        updateTimer = setTimeout(() => performUpdate(), active ? 300 : (state.page === 'updates' ? 3000 : 15000));
      }
    }
  }

  function buildUpdatesPage() {
    const avatar = h('canvas', {width:160, height:160, 'aria-hidden':'true'});
    const index = Math.max(0, state.skins.findIndex((s) => s.name === state.settings.skin));
    if (state.skins.length) loadThumbInto(avatar, index);
    const source = h('div', {class:'setting-row'},
      h('div', {class:'row-label'}, h('span', {class:'row-title'}, 'GitHub Releases'),
        h('span', {class:'row-hint'}, 'icradP / MiaoStep · 仅检查正式版')),
      h('button', {type:'button', class:'link-btn', onClick:() => performUpdate('release_page')}, '查看发布页 ↗'));
    return h('div', {class:'content-column'},
      h('section', {class:'update-hero'}, avatar, h('div', {id:'updateStatus',role:'status','aria-live':'polite'})),
      makeSection('更新设置', [
        toggleRow('auto_check_updates', '自动检查更新', '启动时检查，保持运行时每 24 小时检查一次。发现新版时提醒。'),
        source,
      ], state.platform === 'macos'
        ? '选择“下载并安装”后，喵步会校验新版，在原位置替换应用并重启。设置和自定义角色会保留。也可以先仅下载，稍后再安装。'
        : '点击“下载并安装”后，喵步会校验更新包，自动退出并重启新版。设置和自定义角色会保留。')
    );
  }

  window.addEventListener('miaostep-controls', () => { if (state.settings) performUpdate(); });
  window.addEventListener('focus', () => { if (state.settings) performUpdate(); });

  // Yarn paintings live in the profile, independently of the current cat.
  // Only RGBA texels travel to Rust, never a file path or photo metadata.
  const yarnTools = { yaw:0, pitch:0, tool:'paint', color:'#c44e42', radius:10, layer:0, undo:[], redo:[] };
  const yarnW = 128, yarnH = 64;
  function yarnEncode(bytes) {
    let text = '';
    for (let i=0; i<bytes.length; i+=4096) text += String.fromCharCode(...bytes.subarray(i,i+4096));
    return btoa(text);
  }
  function yarnDecode(text) {
    if (!text) return new Uint8ClampedArray(yarnW*yarnH*4);
    const bytes = atob(text);
    if (bytes.length !== yarnW*yarnH*4) throw new Error('毛线球贴图尺寸不正确');
    return Uint8ClampedArray.from(bytes, c => c.charCodeAt(0));
  }
  function yarnClone(o) { return JSON.parse(JSON.stringify(o)); }
  function yarnButton(label, click, active=false) {
    return h('button',{type:'button',class:'btn btn-sm ' + (active ? 'btn-ink' : 'btn-quiet'), onClick:click},label);
  }

  const BALL_STYLES = [
    ['yarn','毛线球','#efbd48','#a76b15'], ['tennis','网球','#c5db39','#fffdeb'],
    ['soccer','足球','#f8f8f1','#21242b'], ['star','星扣球','#e4473d','#fff6df'],
  ];

  const TOY_KEYS = [
    ['add_toy',5,'添加一个玩具'], ['remove_toy',6,'减少一个玩具'], ['clear_toys',7,'清空所有玩具'],
  ];
  function toyShortcutSection(title, hint='', action=null) {
    return makeSection(title,TOY_KEYS.map(([key,id,label])=>shortcutRow(key,id,label)),hint,action);
  }
  const ballThumbnails = new Map();
  function toyStyle() {
    return state.settings.toy_style || state.settings.yarn_model.style;
  }

  function ballDesign(style) {
    const model=state.settings.yarn_model;
    if (style===model.style) return model;
    const [,,base,thread]=BALL_STYLES.find(([key])=>key===style);
    return {...model,style,base,thread,turns:10,layers:[]};
  }

  function paintBall(canvas,style) {
    const model=ballDesign(style);
    const key=JSON.stringify(model);
    let item=ballThumbnails.get(style);
    if (!item || item.key!==key) {
      const image=rpc('yarn_preview',{model,yaw:0,pitch:0}).then(data=>{
        const bytes=Uint8ClampedArray.from(atob(data),c=>c.charCodeAt(0));
        return new ImageData(bytes,256,256);
      });
      item={key,image};
      ballThumbnails.set(style,item);
    }
    item.image.then(image=>{
      if (canvas.isConnected && ballThumbnails.get(style)===item) {
        canvas.getContext('2d').putImageData(image,0,0);
      }
    }).catch(()=>{ if (ballThumbnails.get(style)===item) ballThumbnails.delete(style); });
  }

  // Snapshot each placed toy before changing the picker. Older profiles
  // only had a count and one shared design, so fill any missing slots here.
  function toySlots(s) {
    const slots=s.toy_slots;
    if (!s.toys_enabled) return slots;
    while(slots.length<s.toy_count) {
      const style=s.toy_mixed ? BALL_STYLES[slots.length%4][0] : (s.toy_style || s.yarn_model.style);
      slots.push({style,size:s.toy_size});
    }
    return slots;
  }
  let startingDesktop=false;
  async function showPlacedToy() {
    if (state.platform!=='windows' || startingDesktop) return;
    startingDesktop=true;
    try {
      await saveQueue;
      if (state.settings.toys_enabled) await rpc('launch_desktop');
    } catch (e) { toast(e.message); }
    finally { startingDesktop=false; }
  }
  function placeToys(next) {
    const s=state.settings;
    if (!s.toys_enabled) s.toy_slots=[];
    s.toys_enabled=next>0;
    s.toy_count=Math.max(1,next);
    if (next) toySlots(s);
    s.toy_slots.length=next;
    scheduleSave(true);
  }
  let editToySizes=false;
  function chooseToy(style) {
    const s=state.settings;
    const slots=toySlots(s);
    if (s.toy_mixed) slots.forEach((slot,i)=>{slot.style=BALL_STYLES[i%4][0];});
    s.toy_style=style;
    s.toy_mixed=false;
    scheduleSave(true);
    renderCurrentPage();
  }

  function buildToyLibrary() {
    const s=state.settings;
    const style=toyStyle();
    const name=BALL_STYLES.find(([key])=>key===style)[1];
    const grid=h('div',{class:'choice-grid toy-choices',role:'group','aria-label':'选择玩具'});
    for (const [key,label] of BALL_STYLES) {
      const canvas=h('canvas',{width:256,height:256,'aria-hidden':'true'});
      grid.append(h('button',{type:'button',class:'choice','data-toy':key,'aria-label':'选择'+label,
        'aria-pressed':String(!s.toy_mixed && style===key),onClick:()=>chooseToy(key)},
        h('span',{class:'choice-icon'},canvas),label));
      paintBall(canvas,key);
    }
    const isCursor=s.cursor==='yarn' && s.yarn_model.style===style;
    const use=h('button',{type:'button',class:'link-btn',onClick:()=>{
      if (isCursor) return switchPage('yarn');
      const {base,thread}=ballDesign(style);
      Object.assign(state.settings.yarn_model,{style,base,thread});
      state.settings.cursor='yarn';
      scheduleSave(true);
      renderCurrentPage();
    }},isCursor?'球体涂装 ›':'用作鼠标');
    const picker=h('section',{class:'section-block choice-block'},
      h('div',{class:'section-title'},h('span',{},s.toy_mixed?'混合球款':'当前玩具 · '+name),use),
      grid);
    const count=s.toys_enabled?s.toy_count:0;
    const adjust=next=>{
      placeToys(next);
      if (next>count) showPlacedToy();
      if (!next) editToySizes=false;
      renderCurrentPage();
    };
    const size=sliderRow('toy_size','玩具大小',5,50,1,'%',{
      integer:true, beforeChange:()=>toySlots(state.settings), hint:'小球用双爪按住。球能托住肚子、落点又对准球心时，小猫会趴上去。'
    });
    const rows=[size,h('div',{class:'setting-row toy-count'},
      h('button',{type:'button',class:'btn add-toy',disabled:count>=24,
        'aria-label':'添加到桌面',onClick:()=>adjust(count+1)},count>=24?'已达 24 个':'＋ 添加到桌面'),
      h('button',{type:'button',class:'btn btn-quiet',disabled:!count,
        'aria-label':'减少一个玩具',onClick:()=>adjust(count-1)},'减少一个'),
      h('button',{type:'button',class:'link-btn',disabled:!count,'aria-label':'清空所有玩具',onClick:()=>adjust(0)},'清空'))];
    if(count && editToySizes) {
      for(let i=0;i<count;i++) {
        const slot=toySlots(s)[i];
        const label=(s.toy_mixed?BALL_STYLES[i%4]:BALL_STYLES.find(([key])=>key===slot.style))[1];
        rows.push(sliderRow('size',(i+1)+' · '+label,5,50,1,'%',{
          integer:true,model:()=>toySlots(state.settings)[i]
        }));
      }
    }
    const editor=count?h('button',{type:'button',class:'link-btn','aria-expanded':String(editToySizes),
      onClick:()=>{editToySizes=!editToySizes;renderCurrentPage();}},editToySizes?'收起':'逐个调整大小'):null;
    const controls=makeSection('桌面玩具 · '+count+' 个',rows,'',editor);
    const missing=TOY_KEYS.some(([key])=>!s.hotkeys[key]);
    const shortcuts=toyShortcutSection('玩具快捷键','',
      h('button',{type:'button',class:'link-btn',onClick:()=>missing?usePresetKeys(true):switchPage('shortcuts')},
        missing?'填入推荐组合':'全部快捷键 ›'));
    const [basic,...games]=buildToyOptions(s);
    return [picker,controls,shortcuts,basic,...games];
  }

  function pointerChoices(windows) {
    const s=state.settings;
    const style=BALL_STYLES.find(([key])=>key===s.yarn_model.style)?.[1]||'毛线球';
    const row=h('div',{class:'choice-grid',role:'group','aria-label':'鼠标外观'});
    const arrow=document.createElementNS(SVG_NS,'svg');
    arrow.setAttribute('viewBox','0 0 48 48');
    arrow.setAttribute('aria-hidden','true');
    const path=document.createElementNS(SVG_NS,'path');
    path.setAttribute('d','M10 4v34l9-9 6 14 6-3-6-14h12Z');
    path.setAttribute('fill','currentColor');
    path.setAttribute('stroke','currentColor');
    path.setAttribute('stroke-linejoin','round');
    arrow.append(path);
    const canvas=h('canvas',{width:256,height:256,'aria-hidden':'true'});
    const choices=[['native','原生鼠标',arrow],['yarn',style,canvas]];
    // The shared factory profile stores the Windows ring. macOS renders
    // it as the system pointer. Reflect that without rewriting the profile.
    const selected=!windows && s.cursor!=='yarn' ? 'native' : s.cursor;
    if (windows) choices.push(['ring','定位环',h('i',{class:'cursor-ring'})],['dot','点击点',h('i',{class:'cursor-dot'})]);
    for (const [key,name,icon] of choices) {
      row.append(h('button',{type:'button',class:'choice','data-cursor':key,
        'aria-pressed':String(selected===key),onClick:()=>{
          if(selected===key)return;
          state.settings.cursor=key;
          scheduleSave(true);
          renderCurrentPage();
          document.querySelector('[data-cursor="'+key+'"]')?.focus({preventScroll:true});
        }},h('span',{class:'choice-icon'},icon),name));
    }
    const edit=h('button',{type:'button',class:windows?'link-btn':'choice edit-ball',onClick:()=>switchPage('yarn')},
      !windows && h('span',{class:'choice-icon'},iconSvg('brush')),'球体涂装',windows?' ›':'');
    if(!windows)row.append(edit);
    // Read-only preview uses the current paint layers, including imports.
    rpc('yarn_preview',{model:s.yarn_model,yaw:0,pitch:0}).then(data=>{
      if(!canvas.isConnected)return;
      const rgba=Uint8ClampedArray.from(atob(data),c=>c.charCodeAt(0));
      canvas.getContext('2d').putImageData(new ImageData(rgba,256,256),0,0);
    }).catch(()=>{canvas.classList.add('preview-missing');});
    return h('section',{class:'section-block choice-block'},
      h('div',{class:'section-title'},h('span',{},'鼠标外观'),windows&&edit),row);
  }

  function buildPointerPage(searchOnly=false) {
    const windows=state.platform==='windows', s=state.settings, yarn=s.cursor==='yarn';
    const controls=[
      toggleRow('follow_enabled','跟随鼠标','暂停后小猫可以自由活动或玩球',renderCurrentPage),
      toggleRow('pet_visible','显示小猫','隐藏后可用菜单或快捷键找回'),
      toggleRow(yarn?'yarn_collision':'cursor_collision','指针碰撞体积',
        yarn?'球形指针可以撞动桌面上的球':'在指针周围为小猫留出空间',renderCurrentPage),
    ];
    if (!s.follow_enabled && !searchOnly) controls.splice(1,0,
      toggleRow('roam_enabled','自由活动','在「跟随与转向」中选择散步、找鼠标或看画面。'));
    if(!yarn && s.cursor_collision) controls.push(sliderRow('cursor_radius','碰撞半径',2,24,1,'点',
      {integer:true,hint:'小尺寸猫咪的有效半径会按爪子能触及的距离缩小。'}));
    const drawing=segmentedRow('cursor_mode','绘制方式',[['全局透明层绘制',false],['鼠标绘制',true]],
      s.cursor_mode?'跟随时小猫紧贴指针，同步移动。':'使用独立的透明窗口，可调跟随距离与延迟。',renderCurrentPage);
    const note=windows
      ? '鼠标绘制将小猫合成到系统光标中，尺寸上限为 256 像素。遇到应用专用指针时会暂时改用透明浮层。'
      : 'macOS 在喵步试玩区使用原生合成光标。跨应用时保留系统指针，鼠标绘制用小浮层贴着指针显示小猫。';
    if(searchOnly){
      const open=h('div',{class:'setting-row'},h('span',{class:'row-title'},'鼠标外观与球体涂装'),
        h('button',{type:'button',class:'link-btn',onClick:()=>switchPage('pointer')},'打开鼠标设置 ›'));
      open.dataset.search='鼠标外观 指针 球体涂装 毛线球 足球 网球 星扣球 原生鼠标 定位环 点击点 球体大小 贴图 图层 绕线 线头 球体不透明度';
      return [makeSection('鼠标与指针',[...controls,drawing,open])].filter(Boolean);
    }
    const mode=makeSection('',[drawing],note);
    mode.classList.add('drawing-section');
    return [makeSection('桌面控制',controls),pointerChoices(windows),mode,
      jumpLinks(['toys','follow','click'])];
  }


  function buildToyOptions(s, includeFollow=true) {
    const toys=[toggleRow('toys_enabled','桌面玩具','拖球时小猫正常跟随，按住停稳后搭爪。快速甩动再松手可以抛球。',()=>{toySlots(state.settings);renderCurrentPage();})];
    if(s.toys_enabled) {
      toys.push(
        toggleRow('toy_mixed','混合球款','依次展示毛线球、网球、足球和星扣球，保留每个玩具的大小。',renderCurrentPage),
        sliderRow('toy_inertia','滚动惯性',0.3,3,0.05,'倍',{hint:'轻推松手或小猫松爪后，球会继续滚动。数值越大，滚得越远。'}),
        toggleRow('toy_fetch','抛球巡回','暂停跟随后生效。小猫会追上球，回推时跟着鼠标的新位置转向。', renderCurrentPage),
        toggleRow('toy_autoplay','小猫自己玩','暂停跟随后，小猫会自己挑球，也可能邀请你一起玩。', renderCurrentPage),
        ...(includeFollow?[toggleRow('follow_enabled','跟随鼠标','两种绘制方式都可以跟随。开启跟随时，小猫不会自主巡回或玩球。',renderCurrentPage)]:[])
      );
    }
    const toysBlock=makeSection('玩具设置',toys,s.toys_enabled?'暂停跟随后，点击猫和球不会穿透。跟随模式下点击会传给下方窗口。':'');
    if (toysBlock) toysBlock.id='toySettings';
    return [toysBlock, ...(s.toys_enabled ? buildToyBehavior(s) : [])].filter(Boolean);
  }

  function buildSoloPlay(s) {
    const rows = [
      sliderRow('toy_push_weight','推着球走',0,100,1,'权重',{integer:true,toggleKey:'toy_push'}),
      toggleRow('toy_push_loop','连续推球','双爪贴着球往返。关闭后只推一段。',renderCurrentPage),
      ...(s.toy_push_loop ? [
        selectRow('toy_push_route','推球路线',[['随机换路线',0],['自由弧线',1],['绕圈',2],['S 形',3]],'转弯时也会贴着球推，到屏幕边缘会向内绕。'),
        toggleRow('toy_push_forever','一直推球','开启随机时长后会延长这轮，但玩累了会停。抓住球可以接管。',renderCurrentPage),
        ...(!s.toy_push_forever || s.toy_random && s.toy_varied_duration ? [
          sliderRow('toy_push_seconds','每轮推球基准时长',3,180,1,'秒',{integer:true})
        ] : []),
        sliderRow('toy_reverse_chance','原路折返概率',0,100,1,'%',{
          integer:true,hint:'其余时候随机换方向。开启后退时可以倒着把球带回来。'
        })
      ] : []),
      sliderRow('toy_bat_weight','左右爪拨球',0,100,1,'权重',{
        integer:true,toggleKey:'toy_bat',hint:'轻拍一到三次，停下来观察。需要开启动作里的拍击。'
      }),
      sliderRow('toy_hunt_weight','捕猎练习',0,100,1,'权重',{
        integer:true,toggleKey:'toy_hunt',hint:'后退蓄力，扑住后再放开。关闭飞扑时贴地靠近。'
      }),
      sliderRow('toy_hunt_rounds','每轮扑抓次数',1,6,1,'次',{integer:true,hint:'开启随机次数时，这是每轮上限。'}),
      sliderRow('toy_miss_chance','飞扑失误概率',0,100,1,'%',{
        integer:true,toggleKey:'toy_miss',hint:'失误时可能扑短或扑过头。碰到球才会弹开，跳得够高就会掠过。'
      }),
      sliderRow('toy_tidy_weight','把球收好',0,100,1,'权重',{
        integer:true,toggleKey:'toy_tidy',hint:'放两个以上的球时，偶尔会把它们逐个推到角落。'
      }),
      selectRow('toy_corner','收球位置',[['远离鼠标的角落',0],['左上角',1],['右上角',2],['左下角',3],['右下角',4]])
    ];
    const once = (label, game) => h('button',{type:'button',class:'btn btn-sm btn-quiet',onClick:async()=>{
      try {
        if (pendingSave) scheduleSave(true);
        await saveQueue;
        await rpc('toy_round',{game});
        toast('已安排一轮，等小猫清醒且空闲时开始。');
      } catch (e) { toast(e.message); }
    }},label);
    const actions=h('div',{class:'setting-row'},
      h('div',{class:'row-label'},h('span',{class:'row-title'},'指定下一轮'),
        h('span',{class:'row-hint'},'暂停跟随后使用。单个球也可以手动整理。')),
      h('div',{class:'row-ctrl'},once('推球','push'),once('练习捕猎','hunt'),once('整理到角落','tidy')));
    actions.dataset.search='指定下一轮 推球 练习捕猎 整理到角落';
    rows.push(actions);
    return makeSection('自己玩什么',rows,'权重影响自己挑选玩法的频率。设为 0 仍可手动安排。指定玩法也会遵循随机设置。');
  }

  function buildToyBehavior(s) {
    const interest = [
      toggleRow('toy_play_dozing','打盹时可以邀玩','趴着打盹时可以晃球、抛球，也可以主动开始玩耍。'),
      toggleRow('toy_no_wake','睡觉时不追球','入睡后暂停邀玩，直到醒来。球仍能滚动。'),
      sliderRow('toy_watch_s','追之前先看球',0.15,2,0.05,'秒',{
        toggleKey:'toy_watch',hint:'自己玩时先找球，看清后才开始计时。关闭只省去观察等待。'
      })
    ];
    if (s.toy_autoplay) {
      interest.push(
        sliderRow('toy_idle_s','最短休息间隔',1,90,1,'秒',{integer:true,hint:'每轮结束后随机多休息一会儿。'}),
        sliderRow('toy_interest','主动玩球概率',0,100,1,'%',{integer:true,hint:'每次休息结束时决定要不要玩。'})
      );
      if (s.toy_fetch) interest.push(sliderRow('toy_delivery','主动送球概率',0,100,1,'%',{
        integer:true,hint:'自己挑球后，按这个概率推给你，其余时候自己玩。'
      }));
    }
    const modes = [
      ['run','跑过去','追球时直接跑，接近球后减速收步。'],
      ['dash','跳跃飞扑','留足落地空间后才会起跳。'],
      ['portal','黑洞穿梭','只用于远处的球。']
    ].map(([key, title, hint]) => sliderRow('toy_' + key + '_weight', title, 0,100,1,'权重',{
      integer:true, toggleKey:key, hint
    }));
    const blocks = [
      makeSection('观察与兴趣',interest),
      makeSection('玩兴与休息',[
        toggleRow('toy_random','随机变化','小猫会看球的位置、滚动速度和周围空间，按玩兴衔接推球、拨球、捕猎或休息。关闭后按指定的玩法、路线和次数执行。',renderCurrentPage),
        ...(s.toy_random ? [
          toggleRow('toy_varied_routes','随机换路线','指定的推球路线会优先出现，中途也会拐向其他路线。'),
          toggleRow('toy_varied_duration','随机时长','勾选「一直推球」时也会随机停下。关闭此项可持续推球。',renderCurrentPage),
          toggleRow('toy_varied_counts','随机次数','捕猎、逗猫、巡回和邀请次数在各自的上限内抽取。'),
          toggleRow('toy_varied_motion','随机步幅和速度','后退和飞扑的距离、快慢会变化。拨球时，空间足够还会偶尔把小球挑起来。'),
          sliderRow('toy_quit_chance','半路放弃概率',0,100,1,'%',{integer:true,hint:'追球时可能停下来休息。整理角落不受影响。'}),
          sliderRow('toy_keep_chance','送球时改主意的概率',0,100,1,'%',{integer:true,hint:'送到一半时改成自己玩，需要开启「小猫自己玩」。'}),
          sliderRow('toy_fetch_rounds','连续巡回上限',1,12,1,'次',{integer:true}),
          sliderRow('toy_rest_seconds','累了休息多久',3,120,1,'秒',{integer:true,hint:'这时可以手动安排下一轮。'}),
          sliderRow('parked_idle_variation','待机节奏浮动',0,45,1,'%',{integer:true,hint:'每轮坐下、趴下和入睡的节奏可快可慢，设为 0 固定。'})
        ]:[])
      ]),
      makeSection('拿球逗猫',[
        toggleRow('toy_tease','晃动手里的球吸引小猫','暂停跟随后，按住桌面球来回晃动或画圈。拖动后停住也会引它扑抓。',renderCurrentPage),
        ...(s.toy_tease ? [
          toggleRow('toy_tease_pounce','近身短扑','按住球时小猫用双爪搭住。拖走就收爪，原地松手有机会趴抱。关闭短扑后贴地伸爪。'),
          sliderRow('toy_tease_chance','晃球引起兴趣的概率',0,100,1,'%',{integer:true,hint:'有兴趣后至少会到球旁抓一次。设为 0 时不追。'}),
          sliderRow('toy_tease_tries','最多追几次',1,5,1,'次',{integer:true}),
          sliderRow('toy_tease_seconds','追球耐心',2,20,1,'秒',{integer:true,hint:'第一次出爪前不会放弃。坐下后，把球停住或再次送到近处可以继续逗它。'})
        ]:[])
      ]),
      makeSection('追球方式',modes,'开关与「动作开关」同步。权重越高，追球时越常选中。设为 0 只停用这一种追球方式，全部为 0 时不追球。')
    ];
    if (s.toy_autoplay) blocks.push(buildSoloPlay(s));
    if (!s.toy_fetch && !s.toy_autoplay) return blocks;
    const invitation = [
      toggleRow('toy_help','够不到球时求助','小猫想玩却被围栏或粉笔线挡住时，偶尔看着球叫一声。',renderCurrentPage)
    ];
    if (s.toy_fetch) invitation.push(toggleRow('toy_invite','送到后邀请我','球停在鼠标旁时，小猫会抬头等你接球。',renderCurrentPage));
    if (s.toy_help || (s.toy_fetch && s.toy_invite)) {
      invitation.push(
        toggleRow('toy_meow','播放喵叫','求助和送球邀请共用这个声音开关。'),
        toggleRow('toy_bubble','显示文字气泡','可以单独关闭声音或文字。',renderCurrentPage)
      );
      if (s.toy_bubble) {
        const input = h('input',{ type:'text',class:'text-box',maxlength:'16',
          'aria-label':'求助和邀请文字',placeholder:'MEOW!',value:s.toy_message });
        input.addEventListener('change',()=>{
          input.value = Array.from(input.value.trim()).slice(0,8).join('');
          state.settings.toy_message = input.value;
          scheduleSave(true);
        });
        const row = h('div',{class:'setting-row'},
          h('div',{class:'row-label'},h('span',{class:'row-title'},'求助和邀请文字'),
            h('span',{class:'row-hint'},'最多 8 个字符。留空显示手绘 MEOW!')), input);
        row.dataset.search = '求助 邀请文字 气泡 toy_message';
        invitation.push(row);
      }
    }
    if (s.toy_fetch && s.toy_invite) {
      invitation.push(
        selectRow('toy_wait_pose','等你接球时',[['随机换姿势',0],['歪头坐等',1],['坐下',2],['趴下',3]],
          '沿用坐下和趴下的动作开关。等待时会继续观察鼠标。'),
        sliderRow('toy_wait_s','每次等你多久',1,30,0.5,'秒'),
        sliderRow('toy_tries','最多邀请几次',1,5,1,'次',{integer:true}),
        toggleRow('toy_fallback','没人接球就自己玩','暂停跟随并开启「小猫自己玩」时，先独自玩一轮，再恢复随机选择。')
      );
    }
    blocks.push(makeSection('求助与邀请',invitation));
    return blocks;
  }

  function buildYarnStudio(active) {
    const t = yarnTools;
    const model=yarnClone(state.settings.yarn_model);
    const save=()=>{state.settings.yarn_model=yarnClone(model);scheduleSave(true);};
    const redraw=()=>{save();renderCurrentPage();};
    const snapshot=()=>{
      t.undo.push(yarnClone(model));
      if (t.undo.length>18) t.undo.shift();
      t.redo.length=0;
    };
    function restore(from, to) {
      if (!from.length) return;
      to.push(yarnClone(model));
      state.settings.yarn_model=from.pop();
      scheduleSave(true);renderCurrentPage();
    }
    const canvas=h('canvas',{width:256,height:256,'aria-label':'毛线球三维画布',class:'yarn-canvas'});
    const context=canvas.getContext('2d');
    const undo=yarnButton('撤销',()=>restore(t.undo,t.redo));
    const redo=yarnButton('重做',()=>restore(t.redo,t.undo));
    let pending=false, busy=false;
    function preview(){
      undo.disabled=!t.undo.length;redo.disabled=!t.redo.length;
      pending=true;
      if (busy) return;
      busy=true;
      requestAnimationFrame(async()=>{
        pending=false;
        try {
          if (!canvas.isConnected) return;
          const data=await rpc('yarn_preview',{model,yaw:t.yaw,pitch:t.pitch});
          if (canvas.isConnected) {
            const rgba=Uint8ClampedArray.from(atob(data),c=>c.charCodeAt(0));
            context.putImageData(new ImageData(rgba,256,256),0,0);
          }
        }catch(err){ toast(err.message); }
        finally { busy=false;if(pending) preview(); }
      });
    }
    function oneMore(){
      if (model.layers.length>=4){toast('最多可以保留 4 个图层');return false;}
      model.layers.push({pixels:'',opacity:1,visible:true});
      t.layer=model.layers.length-1;
      return true;
    }
    const layers=h('div',{class:'yarn-layers'});
    function renderLayers(){
      layers.replaceChildren();
      t.layer=Math.max(0,Math.min(t.layer,model.layers.length-1));
      model.layers.forEach((l,i)=>{
        const row=yarnButton('图层 '+(i+1),()=>{t.layer=i;renderLayers();},i===t.layer);
        row.setAttribute('aria-pressed',String(i===t.layer));
        layers.append(row);
      });
      if (model.layers.length<4) layers.append(yarnButton('＋ 图层',()=>{snapshot();oneMore();renderLayers();preview();save();}));
      if (!model.layers.length) {
        layers.append(h('span',{class:'row-hint'},'落笔后自动新建图层'));
        return;
      }
      const current=model.layers[t.layer];
      const opacity=h('input',{type:'range',min:0,max:100,value:Math.round(current.opacity*100),'aria-label':'图层不透明度'});
      opacity.onpointerdown=snapshot;
      opacity.oninput=()=>{current.opacity=Number(opacity.value)/100;preview();};
      opacity.onchange=save;
      const controls=h('div',{class:'yarn-layer-controls'},
        yarnButton(current.visible?'隐藏':'显示',()=>{snapshot();current.visible=!current.visible;renderLayers();preview();save();}),
        h('label',{},'不透明度 ',opacity),
        yarnButton('置顶',()=>{snapshot();model.layers.push(model.layers.splice(t.layer,1)[0]);t.layer=model.layers.length-1;redraw();}),
        yarnButton('删除',()=>{snapshot();model.layers.splice(t.layer,1);redraw();}));
      layers.append(controls);
    }
    function row(label,control) {
      return h('label',{class:'yarn-property'},h('span',{},label),control);
    }
    function color(key,label){
      const input=h('input',{type:'color',value:model[key],'aria-label':label});
      const before=model[key];
      input.oninput=()=>{model[key]=input.value;preview();};
      input.onchange=()=>{model[key]=before;snapshot();model[key]=input.value;redraw();};
      return row(label,input);
    }
    function slider(label,key,min,max,unit,object=model){
      const value=h('output',{},object[key]+unit);
      const range=h('input',{type:'range',min,max,step:1,value:object[key],'aria-label':label});
      let old=object[key];
      range.oninput=()=>{object[key]=Number(range.value);value.textContent=range.value+unit;preview();};
      range.onchange=()=>{
        if (object===model) {
          model[key]=old;snapshot();model[key]=Number(range.value);old=model[key];save();preview();
        }
      };
      return row(label,h('span',{class:'yarn-scale'},range,value));
    }
    const tools=h('div',{class:'segmented yarn-tools'});
    function switchTool(name) {
      t.tool=name;
      for (const b of tools.children) {
        b.classList.toggle('active',b.dataset.tool===name);
        b.setAttribute('aria-pressed',String(b.dataset.tool===name));
      }
      canvas.style.cursor=name==='rotate'?'grab':'crosshair';
    }
    for(const [name,title] of [['paint','画笔'],['erase','橡皮'],['rotate','旋转']]){
      tools.append(h('button',{type:'button','data-tool':name,onClick:()=>switchTool(name)},title));
    }
    switchTool(t.tool);
    const tint=h('input',{type:'color',value:t.color,'aria-label':'画笔颜色',onInput:e=>{t.color=e.target.value;switchTool('paint');}});
    const tail=h('input',{type:'checkbox',checked:model.tail,'aria-label':'保留线头',
      onChange:e=>{snapshot();model.tail=e.target.checked;save();preview();}});
    const thumb=h('div',{class:'yarn-stage'},canvas,
      h('button',{type:'button',class:'link-btn',onClick:()=>{t.yaw=0;t.pitch=0;preview();}},'回到正面'));
    // Screen coordinates on the unit sphere. Apply the inverse camera
    // rotation before stamping onto the equirectangular texture.
    function local(x,y) {
      const z=Math.sqrt(Math.max(0,1-x*x-y*y));
      const py=y*Math.cos(t.pitch)-z*Math.sin(t.pitch);
      const pz=y*Math.sin(t.pitch)+z*Math.cos(t.pitch);
      return [x*Math.cos(t.yaw)+pz*Math.sin(t.yaw),py,pz*Math.cos(t.yaw)-x*Math.sin(t.yaw)];
    }
    const normals=new Float32Array(yarnW*yarnH*3);
    for(let v=0;v<yarnH;v++){
      const b=((v+0.5)/yarnH-0.5)*Math.PI;
      for(let u=0;u<yarnW;u++){
        const a=((u+0.5)/yarnW-0.5)*2*Math.PI;
        normals.set([Math.sin(a)*Math.cos(b),Math.sin(b),Math.cos(a)*Math.cos(b)],(v*yarnW+u)*3);
      }
    }
    let stroke=null;
    function dab(x,y){
      if(x*x+y*y>1)return;
      const [nx,ny,nz]=local(x,y);
      const c=parseInt(t.color.slice(1),16);
      const cos=Math.cos(t.radius/111);
      const bytes=stroke.bytes;
      for(let j=0,p=0;j<normals.length;j+=3,p+=4){
        if (normals[j]*nx+normals[j+1]*ny+normals[j+2]*nz<cos) continue;
        if(t.tool==='erase'){bytes[p+3]=0;continue;}
        bytes[p]=c>>16;bytes[p+1]=c>>8&255;bytes[p+2]=c&255;bytes[p+3]=255;
      }
    }
    function strokeTo(e) {
      const r=canvas.getBoundingClientRect();
      const x=((e.clientX-r.left)*256/r.width-128)/111;
      const y=((e.clientY-r.top)*256/r.height-128)/111;
      if (stroke.x!==undefined) {
        const dx=x-stroke.x, dy=y-stroke.y;
        if(stroke.rotate){
          t.yaw=(t.yaw-dx*1.5)%(2*Math.PI);
          t.pitch=clampVal(t.pitch+dy*1.5,-Math.PI/2,Math.PI/2);
        } else {
          const count=Math.min(100,Math.ceil(222*Math.hypot(dx,dy)/t.radius));
          for(let k=1;k<count;k++) dab(stroke.x+dx*k/count,stroke.y+dy*k/count);
        }
      }
      if (!stroke.rotate) {
        dab(x,y);
        model.layers[t.layer].pixels=yarnEncode(stroke.bytes);
      }
      stroke.x=x;stroke.y=y;preview();
    }
    canvas.oncontextmenu=e=>e.preventDefault();
    canvas.onpointerdown=e=>{
      if(stroke || ![0,2].includes(e.button))return;
      e.preventDefault();
      const rotate=t.tool==='rotate'||e.button===2||e.altKey;
      if(!rotate){
        snapshot();
        if(!model.layers.length) oneMore();
        model.layers[t.layer].visible=true;
        renderLayers();
      }
      stroke={id:e.pointerId,rotate,bytes:rotate?null:yarnDecode(model.layers[t.layer].pixels)};
      canvas.setPointerCapture(e.pointerId);
      strokeTo(e);
    };
    canvas.onpointermove=e=>{if(stroke?.id===e.pointerId) strokeTo(e);};
    canvas.onlostpointercapture=canvas.onpointerup=canvas.onpointercancel=e=>{
      if(stroke?.id!==e.pointerId)return;
      if(!stroke.rotate)save();
      stroke=null;
    };
    async function importFile(file){
      if(!file)return;
      try{
        if(file.size>8*1024*1024) throw new Error('请使用小于 8 MB 的文件');
        if(file.name.toLowerCase().endsWith('.json')){
          if(file.size>200000) throw new Error('模型文件过大');
          const d=JSON.parse(await file.text());
          if(d.type!=='MiaoStep-Yarn' || d.version!==1 || !Array.isArray(d.layers) || d.layers.length>4 ||
             ![d.base,d.thread].every(x=>/^#[0-9a-f]{6}$/i.test(x)) || !Number.isFinite(d.size) || !Number.isFinite(d.turns)) throw new Error('毛线球模型格式不正确');
          const layers=d.layers.map(l=>{
            if(typeof l.pixels!=='string'||!Number.isFinite(l.opacity))throw new Error('图层数据不正确');
            yarnDecode(l.pixels);
            return {pixels:l.pixels,visible:!!l.visible,opacity:clampVal(l.opacity,0,1)};
          });
          snapshot();
          const style = BALL_STYLES.some(([key])=>key===d.style) ? d.style : 'yarn';
          const opacity = Number.isFinite(d.opacity) ? Math.round(clampVal(d.opacity,10,100)) : 100;
          Object.assign(model,{style,opacity,base:d.base,thread:d.thread,tail:!!d.tail,size:clampVal(d.size,12,30),turns:clampVal(d.turns,6,16),layers});
        }else{
          if(!['image/png','image/jpeg','image/webp'].includes(file.type)) throw new Error('请选择 PNG、JPEG、WebP 或毛线球 JSON');
          if(model.layers.length>=4) throw new Error('请先腾出一个图层');
          const img=await createImageBitmap(file,{resizeWidth:yarnW,resizeHeight:yarnH,resizeQuality:'high'});
          const tmp=h('canvas',{width:yarnW,height:yarnH}).getContext('2d');
          tmp.drawImage(img,0,0,yarnW,yarnH);img.close();
          snapshot();oneMore();
          model.layers[t.layer].pixels=yarnEncode(tmp.getImageData(0,0,yarnW,yarnH).data);
        }
        redraw();toast('已导入毛线球');
      }catch(e){toast(e.message);}
    }
    const file=h('input',{type:'file',hidden:true,accept:'image/png,image/jpeg,image/webp,.json',
      onChange:e=>importFile(e.target.files[0])});
    const download=()=>{
      const json=JSON.stringify({type:'MiaoStep-Yarn',version:1,...model});
      const a=h('a',{href:URL.createObjectURL(new Blob([json],{type:'application/json'})),download:'MiaoStep-Yarn.json'});
      a.click();setTimeout(()=>URL.revokeObjectURL(a.href),10000);
    };
    const apply=yarnButton(active?'已用作鼠标':'用作鼠标',()=>{
      state.settings.cursor='yarn';redraw();
    },!active);
    apply.disabled=active;
    const detach=yarnButton('放到桌面',()=>{
      const count=state.settings.toys_enabled?state.settings.toy_count:0;
      if(count>=24) return toast('桌面已有 24 个玩具');
      if(count) toySlots(state.settings);
      state.settings.toy_style=model.style;
      state.settings.toy_size=model.size;
      state.settings.toy_mixed=false;
      placeToys(count+1);
      showPlacedToy();
      redraw();
      if(state.page==='yarn')switchPage('toys');
    });
    const styles=h('div',{class:'segmented yarn-tools yarn-presets'});
    for(const [style,label,base,line] of BALL_STYLES){
      styles.append(h('button',{type:'button',class:model.style===style?'active':'',
        'aria-pressed':String(model.style===style),onClick:()=>{
          if(model.style===style)return;
          snapshot();
          Object.assign(model,{style,base,thread:line});
          redraw();
        }},label));
    }
    const wool=model.style==='yarn';
    renderLayers();preview();
    return h('section',{class:'section-block yarn-studio'},
      h('div',{class:'section-title'},h('span',{},'球体涂装'),h('div',{class:'yarn-actions'},detach,apply)),
      h('div',{class:'yarn-body'},thumb,
        h('div',{class:'yarn-properties'},styles,slider('球体大小','size',12,30,'%'),slider('球体不透明度','opacity',10,100,'%'),
          wool && slider('绕线密度','turns',6,16,''),
          h('div',{class:'yarn-pair'},color('base','底色'),color('thread',wool?'线色':'花纹色')),
          wool && row('保留线头',tail),tools,h('div',{class:'yarn-pair'},row('画笔',tint),slider('粗细','radius',3,30,'',t)))),
      h('div',{class:'yarn-controls'},layers,
        h('div',{class:'yarn-actions'},file,undo,redo,yarnButton('导入贴图或模型',()=>file.click()),yarnButton('导出模型',download),
          yarnButton('恢复原色',()=>{snapshot();Object.assign(model,yarnClone(state.defaults.yarn_model));redraw();}))),
      h('p',{class:'section-foot'},'直接在球上画。右键拖动或选择“旋转”可查看背面。图片按 2∶1 环绕球面，最多 4 个图层。点击“放到桌面”可把球作为独立玩具，并保留当前鼠标外观。'));
  }

  function activeSkinIndex() {
    return Math.max(0, state.skins.findIndex(s => s.name === state.settings.skin));
  }

  function subjectBounds(buffer, maxRow=160) {
    const rgba = new Uint8ClampedArray(buffer);
    let left=160, top=160, right=0, bottom=0;
    for (let i=0; i<maxRow*160; i++) {
      if (rgba[i*4+3]<64) continue;
      const x=i%160, y=Math.floor(i/160);
      left=Math.min(left,x); top=Math.min(top,y);
      right=Math.max(right,x+1); bottom=Math.max(bottom,y+1);
    }
    return {left,top,right,bottom};
  }

  // A single, static portrait per skin revision. Editing settings never
  // starts an animation or fetches a full-size model.
  let portraitKey = '';
  async function refreshPortrait() {
    const index = activeSkinIndex();
    const key = JSON.stringify([index, state.settings.skin, state.skinRev]);
    if (portraitKey === key) return;
    portraitKey = key;
    const avatar = $('avatarBtn');
    avatar.title = state.settings.skin + ' · 切换角色';
    avatar.setAttribute('aria-label', avatar.title);
    const canvas = $('activePortrait');
    try {
      const data = await fetchRgba(`/api/skin/thumb?index=${index}&portrait=1&rev=${state.skinRev}`);
      if (portraitKey !== key) return;
      const raw = h('canvas', {width:160, height:160});
      paintRgbaCanvas(raw, data, 160);
      const {top, bottom} = subjectBounds(data);
      const head = subjectBounds(data, Math.round(top + (bottom - top) * 0.46));
      const width = Math.max(40, (head.right - head.left) * 1.28, (bottom - top) * 0.80);
      const ctx = canvas.getContext('2d');
      ctx.clearRect(0, 0, 160, 160);
      ctx.drawImage(raw, (head.left + head.right - width) / 2, top - width * 0.115, width, width, 0, 0, 160, 160);
    } catch {
      if (portraitKey === key) {
        portraitKey = '';
        loadThumbInto(canvas, index);
      }
    }
  }

  // In-window mouse play uses a separate instance of the desktop controller.
  // Only the small pet/portal/pointer layers cross the WebView boundary.
  const trialArea = $('mouseTrial');
  const trialSprites = trialArea.querySelector('.trial-sprites');
  const trialDecoder = new TextDecoder();
  let trial = null;

  function paintTrial(buffer) {
    const bytes = new Uint8Array(buffer);
    const split = bytes.indexOf(10);
    if (split < 0) throw new Error('试玩画面格式错误');
    const [fps, layers, regions] = JSON.parse(trialDecoder.decode(bytes.subarray(0, split)));
    let offset = split + 1;
    layers.forEach(([x, y, size, n], i) => {
      const canvas = trialSprites.children[i] || trialSprites.appendChild(h('canvas'));
      if (canvas.width !== n || canvas.height !== n) canvas.width = canvas.height = n;
      canvas.style.width = canvas.style.height = size + 'px';
      canvas.style.transform = 'translate(' + x + 'px,' + y + 'px)';
      const [left, top, width, height] = regions?.[i] || [0, 0, n, n];
      const ctx = canvas.getContext('2d');
      // Keep the backing store stable. Clear and replace in the same
      // paint task so a moving edge can never leave its old shadow behind.
      if (width !== n || height !== n) ctx.clearRect(0, 0, n, n);
      if (width && height) {
        const pixels = new Uint8ClampedArray(buffer, offset, width * height * 4);
        ctx.putImageData(new ImageData(pixels, width, height), left, top);
        offset += pixels.length;
      }
    });
    while (trialSprites.children.length > layers.length) trialSprites.lastChild.remove();
    trialArea.classList.toggle('ready', layers.length > 0);
    return fps;
  }

  function queueTrial(t) {
    if (t !== trial || !t.id || t.raf || t.busy || document.hidden) return;
    t.raf = requestAnimationFrame(now => sampleTrial(t, now));
  }

  async function sampleTrial(t, now) {
    t.raf = 0;
    if (t !== trial || document.hidden) return;
    const active = t.inside || now < t.settle;
    if (!t.dirty && !t.edges.length && !t.wheel) {
      if (!active) return;
      if (now - t.last < 1000 / t.fps - 1) return queueTrial(t);
    }
    const w = trialArea.clientWidth, h = trialArea.clientHeight;
    if (!w || !h) return;
    // Keep both edges of a tap even when down and up occur in one frame.
    // Ordinary movement can always coalesce to the newest position.
    const edge = t.edges.shift();
    const {x, y, buttons, peak} = edge || t;
    const query = new URLSearchParams({
      id:t.id, crop:1, w, h, x:Math.round(x ?? w / 2), y:Math.round(y ?? h / 2),
      buttons, peak:Math.round(peak), wheel:edge ? 0 : Math.round(t.wheel),
      scale:Math.min(window.devicePixelRatio || 1, 2),
      edge:Math.min(screen.width, screen.height) || 1080, hover:t.inside ? 1 : 0,
    });
    if (!edge) { t.dirty = false; t.wheel = 0; t.peak = 0; }
    t.last = now;
    t.busy = true;
    try {
      const buf = await fetchRgba('/api/trial/frame?' + query);
      if (trial === t) t.fps = paintTrial(buf);
    } catch {
      if (trial === t) {
        setTrial(false);
        toast('试玩区暂时无法加载，请重新打开。');
      }
    } finally {
      t.busy = false;
      if (active || t.edges.length || t.dirty || t.wheel) queueTrial(t);
    }
  }

  function endTrial() {
    const old = trial;
    trial = null;
    if (old?.raf) cancelAnimationFrame(old.raf);
    if (old?.id) rpc('end_trial', {id:old.id}).catch(()=>{});
    trialArea.classList.remove('ready', 'inside');
    trialSprites.replaceChildren();
  }

  async function beginTrial() {
    endTrial();
    const t = trial = {id:0, inside:false, edges:[], buttons:0, peak:0, wheel:0,
      fps:60, last:0, settle:0, dirty:true, skin:state.settings.skin, rev:state.skinRev};
    try {
      if (pendingSave) scheduleSave(true);
      await saveQueue;
      if (trial !== t) return;
      const {id} = await rpc('begin_trial');
      if (trial !== t) return rpc('end_trial', {id});
      t.id = id;
      const mode = state.settings.cursor;
      trialArea.dataset.cursor = mode === 'yarn' || state.platform === 'windows' ? mode : 'native';
      queueTrial(t);
    } catch (e) {
      if (trial === t) { setTrial(false); toast(e.message); }
    }
  }

  function setTrial(open) {
    if (!state.settings || open === !!trial) return;
    closeMenus();
    finishRecording();
    pageTransition?.skipTransition();
    arrival?.cancel();
    const gear = $('gearBtn');
    gear.title = open ? '展开设置' : '收起设置，试玩鼠标';
    gear.setAttribute('aria-label',gear.title);
    gear.setAttribute('aria-expanded',String(!open));
    $('settingsPane').hidden = open;
    trialArea.hidden = !open;
    if (open) {
      if (pointerCycleTimer) {clearInterval(pointerCycleTimer);pointerCycleTimer=0;}
      gear.focus({preventScroll:true});
      beginTrial();
    } else {
      endTrial();
      if (state.page === 'playground') {
        rpc('set_live_preview',{enabled:true}).catch(()=>{});
        renderGalleryFrame();
      }
    }
    syncGalleryPlayback();
  }

  function moveTrial(e) {
    const t = trial;
    if (!t) return;
    const bounds = trialArea.getBoundingClientRect();
    const x = e.clientX - bounds.left, y = e.clientY - bounds.top;
    if (x < 0 || x > bounds.width || y < 0 || y > bounds.height) return leaveTrial();
    t.x = x;
    t.y = y;
    if (!t.inside) {
      t.inside = true;
      trialArea.classList.add('inside');
    }
    if (t.press) t.peak = Math.max(t.peak, Math.hypot(x-t.press.x, y-t.press.y));
    const buttons = e.buttons & 7;
    if (t.buttons !== buttons) {
      if (!t.buttons) t.press = {x,y};
      if (!buttons) t.press = null;
      t.buttons = buttons;
      if (t.edges.length >= 12) t.edges.splice(0, 2);
      t.edges.push({x, y, buttons, peak:t.peak});
    }
    trialArea.style.setProperty('--trial-x', x+'px');
    trialArea.style.setProperty('--trial-y', y+'px');
    t.dirty = true;
    queueTrial(t);
  }

  function leaveTrial() {
    const t = trial;
    if (!t || !t.inside) return;
    trialArea.classList.remove('inside');
    t.inside = false;
    t.edges.length = 0;
    t.press = null;
    t.buttons = t.wheel = t.peak = 0;
    // Finish the release and braking at the last in-bounds point.
    t.settle = performance.now() + 1400;
    t.dirty = true;
    queueTrial(t);
  }

  for (const name of ['mouseenter','mousemove','mousedown','mouseup']) {
    trialArea.addEventListener(name, e => {
      if (name === 'mousedown') e.preventDefault();
      moveTrial(e);
    });
  }
  trialArea.addEventListener('mouseleave', leaveTrial);
  for (const name of ['contextmenu','auxclick','dragstart']) {
    trialArea.addEventListener(name,e=>e.preventDefault());
  }
  trialArea.addEventListener('wheel', e => {
    if (!trial) return;
    e.preventDefault();
    moveTrial(e);
    const delta = -e.deltaY * (e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 120 : 1.5);
    if (delta * trial.wheel < 0) trial.wheel = 0;
    trial.wheel = clampVal(trial.wheel + delta, -1920, 1920);
  }, {passive:false});
  window.addEventListener('blur', leaveTrial);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) leaveTrial();
    else if (trial) {trial.dirty=true;queueTrial(trial);}
  });
  new ResizeObserver(() => {
    if (!trial) return;
    if (trial.x != null) {
      trial.x = Math.min(trial.x, trialArea.clientWidth);
      trial.y = Math.min(trial.y, trialArea.clientHeight);
    }
    trial.dirty = true;
    queueTrial(trial);
  }).observe(trialArea);
  window.addEventListener('miaostep-expand-settings',()=>setTrial(false));
  $('gearBtn').addEventListener('click',()=>setTrial(!trial));
  $('closeBtn').addEventListener('click',()=>setTrial(true));

  const tabGroup = {lighting:'general',pointer:'pointer',follow:'pointer',fence:'pointer',click:'pointer',yarn:'pointer',toys:'actions',
    actions:'actions',motion:'actions',rest:'actions',bubbles:'actions',playground:'actions',
    general:'general',workshop:'general',updates:'general',shortcuts:'general'};
  let lastSettingsPage='pointer';
  const widePages=['workshop','playground','yarn'];
  const dockedNav = matchMedia('(min-width: 700px)');
  const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)');
  const navItems = [...document.querySelectorAll('.nav-item')];
  const pageOrder = navItems.map(button => button.dataset.page);
  for (const button of navItems) button.title = button.querySelector('span').textContent;
  dockedNav.addEventListener('change', () => {
    closeMenus();
    renderChrome();
  });
  closeMenus();

  function closeMenus() {
    $('settingsMenu').hidden=!dockedNav.matches;
    $('skinPicker').hidden=true;
    $('avatarBtn').setAttribute('aria-expanded','false');
    $('menuBtn').setAttribute('aria-expanded','false');
  }

  function setSearch(open) {
    $('searchWrap').hidden=!open;
    $('searchBtn').setAttribute('aria-expanded',String(open));
    $('mainTabs').hidden=open;
    if(open) $('searchInput').focus();
    else {
      $('searchInput').value='';
      if(state.search) {
        state.search='';
        renderCurrentPage();
      }
    }
  }

  function jumpLinks(pages) {
    const links=h('div',{class:'jump-links'});
    for(const page of pages) {
      const name=PAGE_META[page][0];
      const icon=document.querySelector('.nav-item[data-page="'+page+'"] .nav-ico')?.cloneNode(true);
      links.append(h('button',{type:'button',onClick:()=>switchPage(page)},icon,
        h('span',{},name),h('span',{class:'chev','aria-hidden':'true'},'›')));
    }
    return links;
  }

  async function selectSkin(index) {
    try {
      // Finish a slider edit before changing the active cat.
      if(pendingSave) scheduleSave(true);
      await saveQueue;
      const res=await rpc('skin_select',{index});
      state.settings=res.settings;
      state.skins=res.skins;
      state.skinRev=res.skin_rev ?? state.skinRev;
      closeMenus();
      updateSidebarHeader();
      renderCurrentPage();
    } catch(e) {toast(e.message);}
  }

  function showSkinPicker() {
    const picker=$('skinPicker');
    const open=picker.hidden;
    closeMenus();
    if(!open||!state.settings)return;
    const choices=h('div',{class:'skin-options'});
    picker.replaceChildren(choices,h('button',{class:'manage-skins',type:'button',onClick:()=>switchPage('general')},'管理角色',h('span',{},'›')));
    for (const skin of state.skins) {
      const canvas=h('canvas',{width:160,height:160,'aria-hidden':'true'});
      const active=skin.name===state.settings.skin;
      choices.append(h('button',{class:'skin-choice',type:'button','aria-pressed':String(active),
        onClick:()=>selectSkin(skin.index)},canvas,h('span',{},skin.name),active?h('b',{'aria-hidden':'true'},'✓'):null));
      loadThumbInto(canvas,skin.index);
    }
    picker.hidden=false;
    $('avatarBtn').setAttribute('aria-expanded','true');
  }

  function returnToSettings() {
    if (!$('searchWrap').hidden) {setSearch(false);return;}
    const page=widePages.includes(state.page)?lastSettingsPage:tabGroup[state.page];
    switchPage(page||'pointer');
  }
  $('brandBtn').addEventListener('click',()=>switchPage('pointer'));
  $('returnBtn').addEventListener('click',returnToSettings);
  $('openSkins').addEventListener('click',()=>switchPage('general'));
  $('openToys').addEventListener('click',()=>switchPage('toys'));
  $('openGallery').addEventListener('click',()=>{
    state.gallery.playing=true;
    switchPage('playground');
  });
  $('avatarBtn').addEventListener('click',showSkinPicker);
  $('menuBtn').addEventListener('click',()=>{
    const open=$('settingsMenu').hidden;
    closeMenus();
    $('settingsMenu').hidden=!open;
    $('menuBtn').setAttribute('aria-expanded',String(open));
  });
  $('searchBtn').addEventListener('click',()=>{
    closeMenus();
    setSearch($('searchWrap').hidden);
  });
  document.querySelectorAll('[data-tab]').forEach(b=>b.addEventListener('click',()=>switchPage(b.dataset.tab)));
  document.addEventListener('pointerdown',e=>{
    if (!e.target.closest('.popover,.sidebar,#menuBtn,#avatarBtn')) closeMenus();
  });
  document.addEventListener('keydown',e=>{
    if(recording || e.isComposing) return;
    if((e.metaKey||e.ctrlKey) && e.key.toLowerCase()==='f' && !widePages.includes(state.page)) {
      e.preventDefault();setTrial(false);closeMenus();setSearch(true);
    }
    if(e.key!=='Escape'||e.defaultPrevented)return;
    if((!dockedNav.matches && !$('settingsMenu').hidden) || !$('skinPicker').hidden) {
      e.preventDefault();closeMenus();
    }else if(trial) {
      e.preventDefault();setTrial(false);
    }else if(!$('searchWrap').hidden || widePages.includes(state.page)) {
      e.preventDefault();returnToSettings();
    }
  });

  function renderChrome(){
    const wide=widePages.includes(state.page) && !state.search;
    const group=tabGroup[state.page];
    $('app').classList.toggle('wide',wide);
    $('app').dataset.view=state.page;
    const primary=state.page===group;
    $('returnBtn').hidden=(primary || (dockedNav.matches && !wide)) && !state.search;
    $('topbarTitle').textContent=state.search?'搜索设置':primary&&!dockedNav.matches?'设置':PAGE_META[state.page][0];
    $('searchBtn').hidden=wide;
    $('mainTabs').hidden=wide||!$('searchWrap').hidden;
    $('openSkins').classList.toggle('active',state.page==='general');
    $('openToys').classList.toggle('active',state.page==='toys');
    $('openGallery').classList.toggle('active',state.page==='playground');
    document.querySelectorAll('[data-tab]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.tab===group)));
    for (const button of navItems) {
      const active = button.dataset.page === state.page;
      button.classList.toggle('active', active);
      if (active) button.setAttribute('aria-current','page');
      else button.removeAttribute('aria-current');
    }
  }

  let pageTransition, arrival;
  let pageRequest = 0;
  function switchPage(page) {
    if(!PAGE_META[page])return;
    setTrial(false);
    closeMenus();
    const request = ++pageRequest;
    pageTransition?.skipTransition();
    arrival?.cancel();
    const animate = !reduceMotion.matches && page !== state.page;
    const step = pageOrder.indexOf(page) < pageOrder.indexOf(state.page) ? -1 : 1;
    // Animate only the changing settings page, keeping navigation fixed.
    if (animate && document.startViewTransition && !widePages.includes(page) && !widePages.includes(state.page)) {
      document.documentElement.style.setProperty('--card-step', String(step));
      const transition = document.startViewTransition(() => {
        if (request === pageRequest) openPage(page);
      });
      pageTransition = transition;
      transition.finished.finally(() => {
        if (pageTransition === transition) pageTransition = null;
      });
      return;
    }
    openPage(page);
    if (animate) {
      arrival = $('settingsPane').animate([
        {transform:'translateX(' + (step * 22) + 'px) scale(.98)', opacity:.4},
        {transform:'none', opacity:1}
      ], {duration:240, easing:'cubic-bezier(.2,.75,.25,1)'});
    }
  }

  function openPage(page) {
    state.search='';
    $('searchInput').value='';
    setSearch(false);
    if(state.page==='fence') refreshFenceScreens();
    if(!widePages.includes(state.page))lastSettingsPage=state.page;
    if(page==='yarn')lastSettingsPage='pointer';
    if(pointerCycleTimer){clearInterval(pointerCycleTimer);pointerCycleTimer=0;}
    if (page === 'playground' && state.page !== 'playground') {
      state.gallery.skin = String(activeSkinIndex());
    }
    state.page=page;
    if (page !== 'playground') syncGalleryPlayback();
    if (page === 'shortcuts' || page === 'toys') syncDesktop();
    $('pageContainer').scrollTop=0;
    rpc('set_live_preview',{enabled:page==='playground'}).catch(()=>{});
    renderCurrentPage();
    if (dockedNav.matches) navItems[pageOrder.indexOf(page)]?.scrollIntoView({block:'nearest'});
  }

  function renderCurrentPage() {
    finishRecording();
    if (!state.settings) return;
    const q = state.search.trim();
    const [title, sub] = q
      ? [`搜索：${q}`, '搜索桌面控制、动作、跟随、气泡与快捷键']
      : PAGE_META[state.page] || PAGE_META.general;
    renderChrome();

    const container = $('pageContainer');
    const scrollTop = container.scrollTop;
    const isWide = !q && widePages.includes(state.page);
    container.classList.toggle('wide-mode', isWide);
    container.replaceChildren();

    let blocks = [];
    if (q) {
      const found = new Set();
      blocks = [
        ...buildMotionPage(), ...buildFollowPage(), ...buildFencePage(), ...buildClickPage(),
        ...buildRestPage(), ...buildGeneralPage(), ...buildLightingPage(), ...buildBubblePage(),
        ...buildPointerPage(true), ...buildToyOptions(state.settings),
        ...buildActionsPage(), ...buildShortcutPage(),
      ].filter((block) => {
        // Prefer the control next to its parameters over a repeated switch.
        for (const el of block.querySelectorAll('input[data-setting]')) {
          if (found.has(el.dataset.setting)) el.closest('.setting-row')?.remove();
          else found.add(el.dataset.setting);
        }
        return block.querySelector('.section-rows')?.children.length;
      });
      if (!blocks.length) {
        blocks = [h('p', { class: 'section-foot', style: 'padding:32px 0;text-align:center' }, '没有找到匹配的设置项')];
      }
      container.append(
        h(
          'div',
          { class: 'content-column' },
          h('div', { class: 'page-intro' }, h('div', {}, h('h2', {}, title), h('p', {}, sub))),
          ...blocks
        )
      );
      container.scrollTop = scrollTop;
      return;
    }

    if (state.page === 'general') {
      blocks = buildGeneralPage();
      blocks.splice(2,0,jumpLinks(['shortcuts','updates','lighting']));
      container.append(h('div', { class: 'content-column' }, ...blocks));
    } else if (state.page === 'fence') {
      container.append(h('div',{class:'content-column fence-page'},...buildFencePage()));
    } else if (state.page === 'lighting') {
      container.append(h('div', {class:'content-column light-page'}, ...buildLightingPage()));
    } else if (state.page === 'pointer') {
      container.append(h('div', {class:'content-column pointer-page'}, ...buildPointerPage()));
    } else if (state.page === 'toys') {
      container.append(h('div', {class:'content-column toy-room'}, ...buildToyLibrary()));
    } else if (state.page === 'yarn') {
      container.append(h('div',{class:'content-column yarn-room'},buildYarnStudio(state.settings.cursor==='yarn')));
    } else if (state.page === 'updates') {
      container.append(buildUpdatesPage());
      displayUpdateInfo();
    } else if (state.page === 'actions') {
      container.append(h('div', { class: 'content-column' },
        h('div', { class: 'page-intro' }, h('div', {}, h('h2', {}, title), h('p', {}, sub))),
        jumpLinks(['motion','rest','bubbles','playground']),
        ...buildActionsPage()
      ));
    } else if (state.page === 'shortcuts') {
      const presets = h('button', { type:'button', class:'link-btn', onClick: usePresetKeys }, '使用推荐组合');
      container.append(h('div', { class:'content-column' },
        h('div', {class:'page-intro'}, h('div', {}, h('h2', {}, title), h('p', {}, sub)), presets),
        ...buildShortcutPage()));
    } else if (['follow', 'click', 'rest', 'bubbles', 'motion'].includes(state.page)) {
      if (state.page === 'follow') blocks = buildFollowPage();
      else if (state.page === 'click') blocks = buildClickPage();
      else if (state.page === 'bubbles') blocks = buildBubblePage();
      else if (state.page === 'motion') blocks = buildMotionPage();
      else blocks = buildRestPage();
      const resetLink = h('button', { type: 'button', class: 'link-btn', onClick: resetAllToDefault }, '恢复默认设置');
      container.append(
        h(
          'div',
          { class: 'content-column' },
          h('div', { class: 'page-intro' }, h('div', {}, h('h2', {}, title), h('p', {}, sub)), resetLink),
          ...blocks
        )
      );
    } else if (state.page === 'workshop') {
      container.append(...buildWorkshopPage());
    } else if (state.page === 'playground') {
      container.append(...buildPlaygroundPage());
    }
    container.scrollTop = scrollTop;
  }

  // Global bindings
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.addEventListener('click', () => {
      switchPage(btn.dataset.page);
    });
  });

  $('searchInput').addEventListener('input', (e) => {
    state.search = e.target.value;
    $('pageContainer').scrollTop = 0;
    renderCurrentPage();
  });

  $('btnOpenDir').addEventListener('click', async () => {
    try { await rpc('open_cats_dir'); } catch (e) { toast(e.message); }
  });

  $('btnWinPlay').addEventListener('click', async () => {
    try { await rpc('launch_playground'); } catch (e) { toast(e.message); }
  });

  $('btnWinDesktop').addEventListener('click', async () => {
    try { await rpc('launch_desktop'); toast('已启动桌面模式'); } catch (e) { toast(e.message); }
  });

  $('fileImportCat').addEventListener('change', async (e) => {
    const f = e.target.files[0];
    e.target.value = '';
    if (!f) return;
    try {
      if (f.size > 4 * 1024 * 1024) throw new Error('角色文件不能超过 4 MB');
      const text = await f.text();
      const res = await rpc('skin_import_json', { json: text, overwrite: false });
      state.skins = res.skins;
      state.skinRev = res.skin_rev;
      state.settings = res.settings;
      state.workshop = res.workshop;
      updateSidebarHeader();
      renderCurrentPage();
      toast(`已导入并切换至「${state.settings.skin}」`);
    } catch (err) {
      toast(err.message);
    }
  });

  $('fileRefPhoto').addEventListener('change', async (e) => {
    const f = e.target.files[0];
    e.target.value = '';
    if (!f) return;
    const url = URL.createObjectURL(f);
    const img = new Image();
    img.src = url;
    try {
      await img.decode();
      state.refPhoto.img = img;
      state.refPhoto.zoom = 100;
      state.refPhoto.panX = 0;
      state.refPhoto.panY = 0;
      renderCurrentPage();
      toast('已载入参考图，可调节透明度在模型上直接吸色描摹');
    } catch {
      toast('无法读取该图片，请使用 PNG / JPG / WebP');
    } finally {
      URL.revokeObjectURL(url);
    }
  });

  window.addEventListener('keydown', async (e) => {
    if (state.page !== 'workshop') return;
    const tag = document.activeElement?.tagName;
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      state.workshop = await rpc(e.shiftKey ? 'workshop_redo' : 'workshop_undo');
      renderCurrentPage();
    } else if (e.key === '[') {
      state.brush.radius = clampVal(state.brush.radius - 1, 0.5, 32);
      if (state.wsTab === 'paint') renderWorkshopInspector();
    } else if (e.key === ']') {
      state.brush.radius = clampVal(state.brush.radius + 1, 0.5, 32);
      if (state.wsTab === 'paint') renderWorkshopInspector();
    } else if (e.key.toLowerCase() === 'b') {
      state.wsTool = 'brush';
      renderCurrentPage();
    } else if (e.key.toLowerCase() === 'e') {
      state.wsTool = 'erase';
      renderCurrentPage();
    } else if (e.key.toLowerCase() === 'i') {
      state.wsTool = 'eyedrop';
      renderCurrentPage();
    }
  });

  // Initialize
  (async () => {
    try {
      const init = await rpc('init');
      state.platform = init.platform;
      state.version = init.version;
      state.settings = init.settings;
      state.defaults = init.defaults;
      state.skins = init.skins;
      state.skinRev = init.skin_rev;
      state.clips = init.clips;
      state.workshop = init.workshop;
      performUpdate();
      document.documentElement.classList.toggle('is-macos', state.platform === 'macos');
      $('winQuickBar').hidden = state.platform !== 'windows';
      updateSidebarHeader();
      renderCurrentPage();
      if (init.errors && init.errors.length) {
        toast(`已忽略 ${init.errors.length} 个损坏的角色文件`);
      }
      if (TOKEN) {
        setInterval(() => {
          fetch(`/api/ping?token=${encodeURIComponent(TOKEN)}`).catch(() => {});
        }, 3500);
        window.addEventListener('pagehide', () => {
          if (navigator.sendBeacon) {
            navigator.sendBeacon(`/api/close?token=${encodeURIComponent(TOKEN)}`);
          }
        });
      }
    } catch (e) {
      $('pageContainer').textContent = '面板初始化失败：' + e.message;
    }
  })();
})();
