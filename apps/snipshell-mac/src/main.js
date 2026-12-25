import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import { marked } from 'marked';
import mermaid from 'mermaid';
import { setLanguage, t } from './i18n.js';

mermaid.initialize({ startOnLoad: false, theme: 'dark', securityLevel: 'loose' });

const tabsStrip = document.getElementById('tabsStrip');
const fileSidebar = document.getElementById('fileSidebar');
const sidebarFolderName = document.getElementById('sidebarFolderName');
const fileTree = document.getElementById('fileTree');
const sidebarSnipList = document.getElementById('sidebarSnipList');
const sidebarRoutesList = document.getElementById('sidebarRoutesList');
const btnToggleHidden = document.getElementById('btnToggleHidden');

const blocksViewport = document.getElementById('blocksViewport');
const emptyHint = document.getElementById('emptyHint');
const ptyStage = document.getElementById('ptyStage');
const ptyTitle = document.getElementById('ptyTitle');
const ptyHosts = document.getElementById('ptyHosts');
const docStage = document.getElementById('docStage');
const docTitle = document.getElementById('docTitle');
const docContent = document.getElementById('docContent');
const docRefreshBtn = document.getElementById('docRefreshBtn');
const composerDock = document.getElementById('composerDock');

const promptPath = document.getElementById('promptPath');
const promptLatency = document.getElementById('promptLatency');
const promptGit = document.getElementById('promptGit');
const gitPopover = document.getElementById('gitPopover');
const promptWg = document.getElementById('promptWg');
const dockerCount = document.getElementById('dockerCount');
const procMetrics = document.getElementById('procMetrics');
const toastMsg = document.getElementById('toastMsg');

const cmdInput = document.getElementById('cmdInput');
const inputHighlight = document.getElementById('inputHighlight');
const acPopover = document.getElementById('acPopover');

const saveSnipDialog = document.getElementById('saveSnipDialog');
const saveSnipTitle = document.getElementById('saveSnipTitle');
const saveSnipForm = document.getElementById('saveSnipForm');
const saveSnipAlias = document.getElementById('saveSnipAlias');
const saveSnipTags = document.getElementById('saveSnipTags');
const saveSnipPayloadInput = document.getElementById('saveSnipPayloadInput');

const dockerDialog = document.getElementById('dockerDialog');
const dockerSearch = document.getElementById('dockerSearch');
const dockerList = document.getElementById('dockerList');
const dockerDetail = document.getElementById('dockerDetail');
const dockerRefreshBtn = document.getElementById('dockerRefreshBtn');
const dockerStatusMsg = document.getElementById('dockerStatusMsg');

const procDialog = document.getElementById('procDialog');
const procSearch = document.getElementById('procSearch');
const procTbody = document.getElementById('procTbody');
const procRefreshBtn = document.getElementById('procRefreshBtn');
const procSummary = document.getElementById('procSummary');

const snipDialog = document.getElementById('snipDialog');
const snipSearch = document.getElementById('snipSearch');
const snipList = document.getElementById('snipList');
const snipPreview = document.getElementById('snipPreview');
const snipInjectBtn = document.getElementById('snipInjectBtn');
const snipNewBtn = document.getElementById('snipNewBtn');
const snipEditBtn = document.getElementById('snipEditBtn');
const snipDelBtn = document.getElementById('snipDelBtn');

const sshDialog = document.getElementById('sshDialog');
const sshSearch = document.getElementById('sshSearch');
const sshList = document.getElementById('sshList');
const sshDetailPane = document.getElementById('sshDetailPane');
const sshNewBtn = document.getElementById('sshNewBtn');

const sshFormDialog = document.getElementById('sshFormDialog');
const sshFormTitle = document.getElementById('sshFormTitle');
const sshHostForm = document.getElementById('sshHostForm');
const sshAliasInput = document.getElementById('sshAliasInput');
const sshPortInput = document.getElementById('sshPortInput');
const sshDestInput = document.getElementById('sshDestInput');
const sshKeySelect = document.getElementById('sshKeySelect');
const sshKeyPathInput = document.getElementById('sshKeyPathInput');
const sshExtraInput = document.getElementById('sshExtraInput');
const sshTagsInput = document.getElementById('sshTagsInput');

const portsDialog = document.getElementById('portsDialog');
const portsSearch = document.getElementById('portsSearch');
const portsTbody = document.getElementById('portsTbody');
const portsRefreshBtn = document.getElementById('portsRefreshBtn');

const confirmCloseDialog = document.getElementById('confirmCloseDialog');
const confirmCloseMsg = document.getElementById('confirmCloseMsg');
const confirmCloseProceedBtn = document.getElementById('confirmCloseProceedBtn');
const srAnnouncer = document.getElementById('srAnnouncer');

const settingsDialog = document.getElementById('settingsDialog');
const setTheme = document.getElementById('setTheme');
const setAccent = document.getElementById('setAccent');
const setTextPrimary = document.getElementById('setTextPrimary');
const setTextSecondary = document.getElementById('setTextSecondary');
const setOpacity = document.getElementById('setOpacity');
const setOpacityVal = document.getElementById('setOpacityVal');
const setFontFamily = document.getElementById('setFontFamily');
const setTermSize = document.getElementById('setTermSize');
const setTermSizeVal = document.getElementById('setTermSizeVal');
const setUiSize = document.getElementById('setUiSize');
const setUiSizeVal = document.getElementById('setUiSizeVal');
const setLineHeight = document.getElementById('setLineHeight');
const setLineHeightVal = document.getElementById('setLineHeightVal');
const setHighContrast = document.getElementById('setHighContrast');
const setReducedMotion = document.getElementById('setReducedMotion');
const setStrongFocus = document.getElementById('setStrongFocus');
const setSrAnnounce = document.getElementById('setSrAnnounce');
const setLanguageSelect = document.getElementById('setLanguageSelect');
const setResetBtn = document.getElementById('setResetBtn');
const setSaveBtn = document.getElementById('setSaveBtn');

let appSettings = null;
let persistedSettings = null;
let settingsConfirmed = false;
let homeDir = '~';
let nextTabId = 1;
let nextBlockId = 1;
let activeTabId = null;
let lastTerminalTabId = null;
let showHiddenFiles = false;
let wireguardActive = false;
let selectedSnipIdx = 0;
let currentSnippets = [];
let currentSshHosts = [];
let selectedSshIdx = 0;
let editingSnipOldAlias = null;
let editingSshOldAlias = null;
let currentPorts = [];
let currentContainers = [];
let selectedContainerIdx = 0;
let currentProcesses = [];
let acCandidates = [];
let acIdx = 0;

const tabs = new Map();
const blockOwner = new Map(); // blockId -> tabId

// Light-dismiss fallback for WebKit/Safari (<dialog closedby="any">)
if (!('closedBy' in HTMLDialogElement.prototype)) {
  const outside = (e, dialog) => {
    const r = dialog.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  };
  for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
    let pressedOutside = false;
    dialog.addEventListener('pointerdown', (e) => {
      pressedOutside = outside(e, dialog);
    });
    dialog.addEventListener('pointerup', (e) => {
      if (pressedOutside && outside(e, dialog)) dialog.close();
    });
  }
}

function escapeHtml(str) {
  return str.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
}

function stripAnsi(str) {
  return str.replace(/\x1b\[[0-9;]*[A-Za-z]/g, '');
}

const ANSI_COLORS = {
  30: '#4b5563', 31: '#f87171', 32: '#34d399', 33: '#fbbf24',
  34: '#60a5fa', 35: '#c084fc', 36: '#38bdf8', 37: '#eceef2',
  90: '#6b7280', 91: '#fca5a5', 92: '#6ee7b7', 93: '#fde047',
  94: '#93c5fd', 95: '#d8b4fe', 96: '#7dd3fc', 97: '#ffffff',
};

function ansiToHtml(line) {
  const parts = line.split(/(\x1b\[[0-9;]*m)/g);
  let html = '';
  let color = null;
  let bold = false;
  for (const part of parts) {
    if (part.startsWith('\x1b[') && part.endsWith('m')) {
      for (const c of part.slice(2, -1).split(';').map(Number)) {
        if (c === 0) { color = null; bold = false; }
        else if (c === 1) bold = true;
        else if ((c === 37 || c === 97) && isLightTheme(appSettings?.theme_preset)) color = 'var(--text-primary)';
        else if (ANSI_COLORS[c]) color = ANSI_COLORS[c];
      }
    } else if (part.length > 0) {
      const style = [color ? `color:${color}` : '', bold ? 'font-weight:600' : ''].filter(Boolean).join(';');
      html += style ? `<span style="${style}">${escapeHtml(part)}</span>` : escapeHtml(part);
    }
  }
  return html;
}

function announce(msg) {
  if (appSettings?.screen_reader_announcements && srAnnouncer) {
    srAnnouncer.textContent = msg;
  }
}

const THEME_PRESETS = {
  'macos-graphite': { text_primary: '#eceef2', text_secondary: '#98a0ad', accent_color: '#0a84ff', light: false, ptyBg: '#101216' },
  obsidian: { text_primary: '#f3f4f6', text_secondary: '#9ca3af', accent_color: '#3b82f6', light: false, ptyBg: '#0a0a0c' },
  'nord-dark': { text_primary: '#eceff4', text_secondary: '#b4becd', accent_color: '#88c0d0', light: false, ptyBg: '#2e3440' },
  'midnight-ink': { text_primary: '#c0caf5', text_secondary: '#7aa2f7', accent_color: '#7aa2f7', light: false, ptyBg: '#16161e' },
  'high-contrast-dark': { text_primary: '#ffffff', text_secondary: '#d1d5db', accent_color: '#38bdf8', light: false, ptyBg: '#08090b' },
  'slate-light': { text_primary: '#1c1e24', text_secondary: '#525866', accent_color: '#007aff', light: true, ptyBg: '#f5f6f8' },
  'paper-warm': { text_primary: '#1f1d1a', text_secondary: '#5c574f', accent_color: '#0a66c2', light: true, ptyBg: '#f7f4ee' },
};

function isLightTheme(preset) {
  return Boolean(THEME_PRESETS[preset]?.light);
}

function applySettings(s) {
  appSettings = s;
  const root = document.documentElement;
  const preset = s.theme_preset || 'macos-graphite';
  const presetMeta = THEME_PRESETS[preset] || THEME_PRESETS['macos-graphite'];
  root.setAttribute('data-theme', preset);
  root.style.setProperty('--mac-blue', s.accent_color || presetMeta.accent_color);
  root.style.setProperty('--text-primary', s.text_primary || presetMeta.text_primary);
  root.style.setProperty('--text-secondary', s.text_secondary || presetMeta.text_secondary);
  root.style.setProperty('--surface-opacity', String(s.surface_opacity ?? 0.84));
  root.style.setProperty('--font-mono', `"${s.font_family || 'SF Mono'}", Menlo, Monaco, monospace`);
  root.style.setProperty('--term-font-size', `${s.terminal_font_size || 13}px`);
  root.style.setProperty('--ui-font-size', `${s.ui_font_size || 13}px`);
  root.style.setProperty('--term-line-height', String(s.line_height ?? 1.48));

  root.classList.toggle('a11y-high-contrast', Boolean(s.high_contrast));
  root.classList.toggle('a11y-reduced-motion', Boolean(s.reduced_motion));
  root.classList.toggle('a11y-strong-focus', Boolean(s.strong_focus_ring));

  mermaid.initialize({ startOnLoad: false, theme: presetMeta.light ? 'default' : 'dark', securityLevel: 'loose' });
  setLanguage(s.language || 'es');

  // Sync live with all open xterm.js instances
  for (const tab of tabs.values()) {
    if (tab.term) {
      tab.term.options.fontFamily = `"${s.font_family || 'SF Mono'}", Menlo, Monaco, monospace`;
      tab.term.options.fontSize = s.terminal_font_size || 13;
      tab.term.options.lineHeight = s.line_height ? Math.min(1.5, Math.max(1.0, s.line_height / 1.23)) : 1.2;
      tab.term.options.cursorBlink = !s.reduced_motion;
      tab.term.options.theme = {
        background: presetMeta.ptyBg,
        foreground: s.text_primary || presetMeta.text_primary,
        cursor: s.accent_color || presetMeta.accent_color,
      };
      if (tab.ptyActive && tab.fitAddon) {
        tab.fitAddon.fit();
        invoke('pty_resize', { tabId: tab.id, cols: tab.term.cols, rows: tab.term.rows });
      }
    }
  }
}

function populateSettingsForm(s) {
  setTheme.value = s.theme_preset || 'macos-graphite';
  setAccent.value = s.accent_color || '#0a84ff';
  setTextPrimary.value = s.text_primary || '#eceef2';
  setTextSecondary.value = s.text_secondary || '#98a0ad';
  setOpacity.value = String(s.surface_opacity ?? 0.84);
  setOpacityVal.textContent = `${Math.round((s.surface_opacity ?? 0.84) * 100)}%`;
  setFontFamily.value = s.font_family || 'SF Mono';
  setTermSize.value = String(s.terminal_font_size || 13);
  setTermSizeVal.textContent = `${s.terminal_font_size || 13}px`;
  setUiSize.value = String(s.ui_font_size || 13);
  setUiSizeVal.textContent = `${s.ui_font_size || 13}px`;
  setLineHeight.value = String(s.line_height ?? 1.48);
  setLineHeightVal.textContent = Number(s.line_height ?? 1.48).toFixed(2);
  setHighContrast.checked = Boolean(s.high_contrast);
  setReducedMotion.checked = Boolean(s.reduced_motion);
  setStrongFocus.checked = Boolean(s.strong_focus_ring);
  setSrAnnounce.checked = s.screen_reader_announcements !== false;
  setLanguageSelect.value = s.language || 'es';
}

function readSettingsFromForm() {
  return {
    ...(appSettings || {}),
    theme_preset: setTheme.value,
    accent_color: setAccent.value,
    text_primary: setTextPrimary.value,
    text_secondary: setTextSecondary.value,
    surface_opacity: parseFloat(setOpacity.value),
    font_family: setFontFamily.value,
    terminal_font_size: parseInt(setTermSize.value, 10),
    ui_font_size: parseInt(setUiSize.value, 10),
    line_height: parseFloat(setLineHeight.value),
    high_contrast: setHighContrast.checked,
    reduced_motion: setReducedMotion.checked,
    strong_focus_ring: setStrongFocus.checked,
    screen_reader_announcements: setSrAnnounce.checked,
    language: setLanguageSelect.value,
  };
}

function openSettingsDialog() {
  settingsConfirmed = false;
  if (persistedSettings) {
    populateSettingsForm(persistedSettings);
    applySettings(persistedSettings);
  }
  settingsDialog.showModal();
}

settingsDialog.addEventListener('close', () => {
  if (!settingsConfirmed && persistedSettings) {
    applySettings(persistedSettings);
  }
});

function showToast(msg) {
  toastMsg.textContent = msg;
  setTimeout(() => {
    if (toastMsg.textContent === msg) toastMsg.textContent = '';
  }, 2400);
}

function activeTab() {
  return tabs.get(activeTabId);
}

function createTab(initialCwd = homeDir) {
  const id = nextTabId++;
  const container = document.createElement('div');
  container.className = 'tab-blocks';

  const tab = {
    id,
    kind: 'terminal',
    docPath: '',
    docSshTabId: null,
    docLastText: '',
    cwd: initialCwd,
    cwdShort: '~',
    sshMode: false,
    sshAlias: '',
    remoteCwd: '~',
    blocksEl: container,
    blocks: new Map(),
    history: [],
    histIdx: -1,
    runningBlockId: null,
    activeCmd: '',
    ptyActive: false,
    ptyLabel: '',
    term: null,
    fitAddon: null,
    ptyPane: null,
  };
  tabs.set(id, tab);
  lastTerminalTabId = id;
  switchTab(id);
  return tab;
}

function openDocTab(filePath, sshTabId = null) {
  const existing = Array.from(tabs.values()).find(
    (t) => t.kind === 'doc' && t.docPath === filePath && t.docSshTabId === sshTabId
  );
  if (existing) {
    switchTab(existing.id);
    return existing;
  }
  const id = nextTabId++;
  const tab = {
    id,
    kind: 'doc',
    docPath: filePath,
    docSshTabId: sshTabId,
    docLastText: '',
    cwd: activeTab()?.cwd || homeDir,
    cwdShort: '~',
    sshMode: false,
    sshAlias: '',
    remoteCwd: '~',
    blocksEl: document.createElement('div'),
    blocks: new Map(),
    history: [],
    histIdx: -1,
    runningBlockId: null,
    activeCmd: '',
    ptyActive: false,
    ptyLabel: '',
    term: null,
    fitAddon: null,
    ptyPane: null,
  };
  tabs.set(id, tab);
  switchTab(id);
  return tab;
}

const MD_ALLOWED_TAGS = new Set([
  'h1', 'h2', 'h3', 'h4', 'h5', 'h6',
  'p', 'br', 'hr', 'blockquote', 'pre', 'code',
  'ul', 'ol', 'li', 'dl', 'dt', 'dd',
  'table', 'thead', 'tbody', 'tfoot', 'tr', 'th', 'td',
  'strong', 'b', 'em', 'i', 'del', 's', 'u', 'mark', 'small', 'sub', 'sup',
  'a', 'img', 'input', 'details', 'summary', 'span', 'div', 'kbd',
]);

const MD_DROP_WITH_CONTENT = new Set([
  'script', 'style', 'iframe', 'object', 'embed', 'applet',
  'form', 'textarea', 'select', 'button', 'svg', 'math',
  'link', 'meta', 'base', 'noscript',
]);

function isSafeUrl(raw, allowRelative = true) {
  const val = (raw || '').trim();
  if (!val) return false;
  // Strip control characters and whitespace that browsers ignore in schemes
  const normalized = val.replace(/[\u0000-\u0020]+/g, '').toLowerCase();
  if (
    normalized.startsWith('javascript:') ||
    normalized.startsWith('vbscript:') ||
    normalized.startsWith('data:')
  ) {
    return false;
  }
  if (
    normalized.startsWith('http://') ||
    normalized.startsWith('https://') ||
    normalized.startsWith('mailto:') ||
    normalized.startsWith('#')
  ) {
    return true;
  }
  return allowRelative && !/^[a-z][a-z0-9+.-]*:/i.test(normalized);
}

function sanitizeMarkdownHtml(rawHtml) {
  const parser = new DOMParser();
  const doc = parser.parseFromString(rawHtml, 'text/html');

  const sanitizeNode = (node) => {
    const children = Array.from(node.childNodes);
    for (const child of children) {
      if (child.nodeType === Node.COMMENT_NODE) {
        child.remove();
        continue;
      }
      if (child.nodeType !== Node.ELEMENT_NODE) continue;

      const tag = child.tagName.toLowerCase();
      if (MD_DROP_WITH_CONTENT.has(tag)) {
        child.remove();
        continue;
      }
      if (!MD_ALLOWED_TAGS.has(tag)) {
        // Unwrap disallowed container tags while keeping safe text/children
        sanitizeNode(child);
        while (child.firstChild) {
          child.parentNode.insertBefore(child.firstChild, child);
        }
        child.remove();
        continue;
      }

      for (const attr of Array.from(child.attributes)) {
        const name = attr.name.toLowerCase();
        const value = attr.value;
        let keep = false;
        if (name === 'title' || name === 'dir' || name === 'lang') {
          keep = true;
        } else if (tag === 'a' && (name === 'href' || name === 'target' || name === 'rel')) {
          keep = name !== 'href' || isSafeUrl(value);
        } else if (tag === 'img' && (name === 'src' || name === 'alt' || name === 'width' || name === 'height')) {
          keep = name !== 'src' || isSafeUrl(value);
        } else if ((tag === 'code' || tag === 'pre') && name === 'class') {
          keep = true;
        } else if ((tag === 'th' || tag === 'td') && (name === 'align' || name === 'colspan' || name === 'rowspan')) {
          keep = true;
        } else if (tag === 'ol' && name === 'start') {
          keep = /^\d+$/.test(value);
        } else if (tag === 'input' && (name === 'type' || name === 'checked' || name === 'disabled')) {
          keep = name !== 'type' || value.toLowerCase() === 'checkbox';
        }
        if (!keep) child.removeAttribute(attr.name);
      }

      if (tag === 'input' && child.getAttribute('type')?.toLowerCase() !== 'checkbox') {
        child.remove();
        continue;
      }
      if (tag === 'a' && child.getAttribute('target') === '_blank') {
        child.setAttribute('rel', 'noopener noreferrer');
      }
      sanitizeNode(child);
    }
  };

  sanitizeNode(doc.body);
  return doc.body.innerHTML;
}

async function renderDocTab(tab, force = false) {
  if (!tab || tab.kind !== 'doc') return;
  docTitle.textContent = tab.docSshTabId ? `ssh:${tab.docPath}` : tab.docPath;
  try {
    const mdText = await invoke('read_file_text', {
      path: tab.docPath,
      tabId: tab.docSshTabId,
    });
    if (!force && mdText === tab.docLastText) return;
    tab.docLastText = mdText;

    const rawHtml = marked.parse(mdText, { gfm: true, breaks: true });
    docContent.innerHTML = sanitizeMarkdownHtml(rawHtml);

    // Render Mermaid blocks cleanly
    const mermaidPres = docContent.querySelectorAll('pre > code.language-mermaid');
    let idx = 0;
    for (const codeEl of mermaidPres) {
      const pre = codeEl.parentElement;
      const def = codeEl.textContent || '';
      const box = document.createElement('div');
      box.className = 'mermaid-box';
      try {
        const { svg } = await mermaid.render(`mmd-${tab.id}-${Date.now()}-${idx++}`, def);
        box.innerHTML = svg;
      } catch (e) {
        box.textContent = `Mermaid error: ${e}`;
      }
      pre.replaceWith(box);
    }

    // Wrap remaining code blocks with Copy + optional Run buttons
    for (const codeEl of docContent.querySelectorAll('pre > code')) {
      const pre = codeEl.parentElement;
      const cls = codeEl.className || '';
      const isShell = /language-(bash|sh|zsh|shell)/.test(cls);
      const codeText = codeEl.textContent || '';

      const wrap = document.createElement('div');
      wrap.className = 'doc-code-wrap';
      const bar = document.createElement('div');
      bar.className = 'doc-code-actions';

      const copyBtn = document.createElement('button');
      copyBtn.type = 'button';
      copyBtn.className = 'blk-btn';
      copyBtn.style.opacity = '1';
      copyBtn.textContent = t('block.cmd') === 'Cmd' ? 'Copiar' : 'Copy';
      copyBtn.onclick = async () => {
        await navigator.clipboard.writeText(codeText);
        showToast(t('toast.cmd_copied'));
      };
      bar.appendChild(copyBtn);

      if (isShell) {
        const runBtn = document.createElement('button');
        runBtn.type = 'button';
        runBtn.className = 'blk-btn';
        runBtn.style.opacity = '1';
        runBtn.textContent = '▶ Run';
        runBtn.onclick = () => {
          const targetTermId = lastTerminalTabId && tabs.has(lastTerminalTabId)
            ? lastTerminalTabId
            : Array.from(tabs.values()).find((x) => x.kind === 'terminal')?.id;
          if (targetTermId) {
            switchTab(targetTermId);
            executeCommand(codeText.trim());
          }
        };
        bar.appendChild(runBtn);
      }

      pre.replaceWith(wrap);
      wrap.appendChild(bar);
      wrap.appendChild(pre);
    }
  } catch (err) {
    docContent.textContent = String(err);
  }
}

function hasActiveWork(tab) {
  return Boolean(tab && (tab.runningBlockId !== null || tab.ptyActive || tab.sshMode));
}

function askConfirmClose(message) {
  return new Promise((resolve) => {
    let resolved = false;
    confirmCloseMsg.textContent = message;
    const onClose = () => {
      confirmCloseDialog.removeEventListener('close', onClose);
      if (!resolved) resolve(false);
    };
    confirmCloseDialog.addEventListener('close', onClose);
    confirmCloseProceedBtn.onclick = () => {
      resolved = true;
      confirmCloseDialog.close();
      resolve(true);
    };
    confirmCloseDialog.showModal();
  });
}

async function closeTab(id) {
  if (tabs.size <= 1) return;
  const tab = tabs.get(id);
  if (!tab) return;
  if (hasActiveWork(tab)) {
    const ok = await askConfirmClose(t('confirm.tab_close'));
    if (!ok) return;
  }
  await invoke('close_tab_cleanup', {
    tabId: id,
    runningBlockId: tab.runningBlockId,
  });
  if (tab.ptyPane) tab.ptyPane.remove();
  tabs.delete(id);
  if (activeTabId === id) {
    const remaining = Array.from(tabs.keys());
    switchTab(remaining[remaining.length - 1]);
  } else {
    renderTabs();
  }
}

function switchTab(id) {
  activeTabId = id;
  const tab = activeTab();
  if (!tab) return;
  if (tab.kind === 'terminal') lastTerminalTabId = id;
  gitPopover.classList.add('hidden');

  if (tab.kind === 'doc') {
    blocksViewport.classList.add('hidden');
    ptyStage.classList.add('hidden');
    composerDock.classList.add('hidden');
    docStage.classList.remove('hidden');
    renderTabs();
    renderDocTab(tab, true);
    return;
  }

  docStage.classList.add('hidden');
  blocksViewport.innerHTML = '';
  if (tab.blocks.size === 0) {
    blocksViewport.appendChild(emptyHint);
  }
  blocksViewport.appendChild(tab.blocksEl);

  for (const t of tabs.values()) {
    if (t.ptyPane) t.ptyPane.classList.toggle('hidden', t.id !== id);
  }

  if (tab.ptyActive) {
    blocksViewport.classList.add('hidden');
    composerDock.classList.add('hidden');
    ptyStage.classList.remove('hidden');
    ptyTitle.textContent = tab.ptyLabel;
    if (tab.fitAddon) {
      requestAnimationFrame(() => {
        tab.fitAddon.fit();
        invoke('pty_resize', { tabId: tab.id, cols: tab.term.cols, rows: tab.term.rows });
        tab.term.focus();
      });
    }
  } else {
    ptyStage.classList.add('hidden');
    blocksViewport.classList.remove('hidden');
    composerDock.classList.remove('hidden');
    cmdInput.focus();
  }

  renderTabs();
  refreshStatusAndFiles();
}

function getTabIconInfo(tab) {
  const cmdStr = (tab.activeCmd || (tab.ptyActive ? tab.ptyLabel : '') || '').toLowerCase();
  const base = cmdStr.replace(/^ssh:[^\s]+\s*·?\s*/, '').trim().split(/\s+/)[0]?.split('/').pop() || '';

  if (['agy', 'antigravity', 'claude', 'opencode', 'codex', 'aider'].includes(base)) {
    return {
      cls: 'agent',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5"><path d="M8 2l1.6 4.4L14 8l-4.4 1.6L8 14l-1.6-4.4L2 8l4.4-1.6L8 2z"/></svg>',
    };
  }
  if (['node', 'pnpm', 'npm', 'yarn', 'bun', 'vite'].includes(base)) {
    return {
      cls: 'runtime',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M8 1.8l5.2 3v6.4l-5.2 3-5.2-3V4.8l5.2-3z"/></svg>',
    };
  }
  if (base === 'docker') {
    return {
      cls: 'agent',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2" y="7" width="12" height="5" rx="1.5"/><rect x="4" y="4" width="3" height="3"/><rect x="8" y="4" width="3" height="3"/></svg>',
    };
  }
  if (['cargo', 'rustc'].includes(base)) {
    return {
      cls: 'rust',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><circle cx="8" cy="8" r="3"/><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2"/></svg>',
    };
  }
  if (['psql', 'mysql', 'redis-cli', 'nginx'].includes(base)) {
    return {
      cls: 'runtime',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><ellipse cx="8" cy="4" rx="5" ry="2"/><path d="M3 4v8c0 1.1 2.2 2 5 2s5-.9 5-2V4"/></svg>',
    };
  }
  if (['vim', 'nvim', 'nano'].includes(base)) {
    return {
      cls: 'runtime',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M3 13l1.5-4.5L11 2l3 3-6.5 6.5L3 13z"/></svg>',
    };
  }
  if (tab.sshMode) {
    return {
      cls: 'ssh',
      svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2" y="2.5" width="12" height="4.5" rx="1"/><rect x="2" y="9" width="12" height="4.5" rx="1"/></svg>',
    };
  }
  return {
    cls: '',
    svg: '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M3.5 5l3 3-3 3M8 11h4.5"/></svg>',
  };
}

async function refreshSidebarExtras() {
  try {
    const snippets = await invoke('list_snippets');
    sidebarSnipList.innerHTML = '';
    const onlySnips = snippets.filter((s) => s.kind !== 'ssh_host').slice(0, 10);
    if (onlySnips.length === 0) {
      sidebarSnipList.innerHTML = '<li class="file-row" style="color:var(--text-muted)">—</li>';
    } else {
      for (const s of onlySnips) {
        const li = document.createElement('li');
        li.className = 'file-row';
        li.title = s.payload;
        li.innerHTML = `<span style="color:var(--sem-cyan);font-family:var(--font-mono)">!${escapeHtml(s.alias)}</span>`;
        li.onclick = async () => {
          const tab = activeTab();
          if (tab?.ptyActive) {
            await invoke('pty_write', { tabId: tab.id, data: s.payload });
            tab.term?.focus();
          } else {
            cmdInput.value = s.payload;
            renderHighlight();
            cmdInput.focus();
          }
        };
        sidebarSnipList.appendChild(li);
      }
    }
  } catch {}

  try {
    const dirs = await invoke('list_frequent_dirs');
    sidebarRoutesList.innerHTML = '';
    if (dirs.length === 0) {
      sidebarRoutesList.innerHTML = '<li class="file-row" style="color:var(--text-muted)">—</li>';
    } else {
      for (const dir of dirs.slice(0, 8)) {
        const li = document.createElement('li');
        li.className = 'file-row';
        li.title = dir;
        const name = dir === '/' ? '/' : dir.split('/').pop() || dir;
        const folderSvg = '<svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" style="color:var(--mac-blue);flex-shrink:0"><path d="M1.5 3.5A1.5 1.5 0 013 2h3.1l1.4 1.5H13A1.5 1.5 0 0114.5 5v7.5A1.5 1.5 0 0113 14H3a1.5 1.5 0 01-1.5-1.5v-9z"/></svg>';
        li.innerHTML = `${folderSvg}<span>${escapeHtml(name)}</span>`;
        li.onclick = () => executeCommand(`cd ${dir.includes(' ') ? `"${dir}"` : dir}`);
        sidebarRoutesList.appendChild(li);
      }
    }
  } catch {}
}

function renderTabs() {
  tabsStrip.innerHTML = '';
  for (const tab of tabs.values()) {
    const btn = document.createElement('div');
    btn.className = `tab-item ${tab.id === activeTabId ? 'active' : ''}`;
    btn.setAttribute('role', 'tab');
    if (tab.kind === 'doc') {
      const name = tab.docPath.split('/').pop() || 'doc.md';
      const svg = '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M3 2.5h6.5L13 6v7.5H3v-11z"/><path d="M5.5 8.5h5M5.5 11h3.5"/></svg>';
      btn.innerHTML = `<span class="tab-icon agent">${svg}</span><span class="tab-label">${escapeHtml(name)}</span>`;
    } else {
      const folder = tab.sshMode
        ? `ssh:${tab.sshAlias}`
        : (tab.cwd === '/' ? '/' : tab.cwd.split('/').pop() || '~');
      const cmdShort = tab.activeCmd ? tab.activeCmd.trim().split(/\s+/)[0] : '';
      const label = tab.ptyActive
        ? tab.ptyLabel.split(' ')[0]
        : (cmdShort ? `${folder} · ${cmdShort}` : folder);
      const icon = getTabIconInfo(tab);
      const liveDot = (tab.runningBlockId !== null || tab.ptyActive) ? '<span class="tab-live-dot"></span>' : '';
      btn.innerHTML = `<span class="tab-icon ${icon.cls}">${icon.svg}</span><span class="tab-label">${escapeHtml(label)}</span>${liveDot}`;
    }
    if (tabs.size > 1) {
      const close = document.createElement('button');
      close.type = 'button';
      close.className = 'tab-close';
      close.textContent = '×';
      close.onclick = (e) => {
        e.stopPropagation();
        closeTab(tab.id);
      };
      btn.appendChild(close);
    }
    btn.onclick = () => switchTab(tab.id);
    tabsStrip.appendChild(btn);
  }
}

async function refreshFileTree() {
  const tab = activeTab();
  if (!tab) return;
  const targetPath = tab.sshMode ? tab.remoteCwd : tab.cwd;
  const folder = targetPath === '/' ? '/' : targetPath.split('/').pop() || '~';
  sidebarFolderName.textContent = tab.sshMode ? `ssh:${folder}` : folder;
  try {
    const entries = await invoke('list_dir_entries', {
      path: targetPath,
      showHidden: showHiddenFiles,
      tabId: tab.sshMode ? tab.id : null,
    });
    fileTree.innerHTML = '';
    for (const item of entries) {
      const li = document.createElement('li');
      li.className = `file-row ${item.is_dir ? 'is-dir' : ''}`;
      li.title = item.path;
      const icon = item.is_dir
        ? '<svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor"><path d="M1.5 3.5A1.5 1.5 0 013 2h3.1l1.4 1.5H13A1.5 1.5 0 0114.5 5v7.5A1.5 1.5 0 0113 14H3a1.5 1.5 0 01-1.5-1.5v-9z"/></svg>'
        : '<svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M4 2.5h5l3 3v8H4v-11z"/></svg>';
      const isMd = !item.is_dir && /\.(md|markdown)$/i.test(item.name);
      const previewBtnHtml = isMd
        ? '<button type="button" class="file-preview-btn" title="Vista previa Markdown">MD</button>'
        : '';
      li.innerHTML = `${icon}<span>${escapeHtml(item.name)}</span>${previewBtnHtml}`;
      li.onclick = async (ev) => {
        if (ev.target.closest('.file-preview-btn')) {
          openDocTab(item.path, tab.sshMode ? tab.id : null);
          return;
        }
        if (item.is_dir) {
          if (tab.sshMode) {
            tab.remoteCwd = item.path;
            refreshFileTree();
          } else {
            tab.cwd = item.path;
            await refreshStatusAndFiles();
          }
        } else {
          const quoted = item.name.includes(' ') ? `"${item.name}"` : item.name;
          if (tab.ptyActive) {
            await invoke('pty_write', { tabId: tab.id, data: `${quoted} ` });
            tab.term?.focus();
          } else {
            cmdInput.value += (cmdInput.value && !cmdInput.value.endsWith(' ') ? ' ' : '') + quoted;
            renderHighlight();
            cmdInput.focus();
          }
        }
      };
      fileTree.appendChild(li);
    }
  } catch {
    if (tab.sshMode) {
      fileTree.innerHTML = '<li class="file-row" style="color:var(--text-muted)">Esperando sesión SSH…</li>';
    }
  }
}

function renderBreadcrumbs(tab) {
  promptPath.innerHTML = '';
  const isRemote = tab.sshMode;
  const fullPath = isRemote ? tab.remoteCwd : tab.cwd;
  const display = isRemote ? fullPath : (tab.cwdShort || fullPath);

  if (isRemote) {
    const hostSpan = document.createElement('span');
    hostSpan.style.color = 'var(--sem-green)';
    hostSpan.style.fontWeight = '600';
    hostSpan.textContent = `ssh:@${tab.sshAlias}:`;
    promptPath.appendChild(hostSpan);
  }

  if (display === '~' || display === '/') {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'crumb-btn';
    btn.textContent = display;
    btn.onclick = () => executeCommand(`cd ${display}`);
    promptPath.appendChild(btn);
    return;
  }

  const parts = fullPath.split('/').filter(Boolean);
  const rootBtn = document.createElement('button');
  rootBtn.type = 'button';
  rootBtn.className = 'crumb-btn';
  rootBtn.textContent = '/';
  rootBtn.onclick = () => executeCommand('cd /');
  promptPath.appendChild(rootBtn);

  parts.forEach((seg, idx) => {
    const sep = document.createElement('span');
    sep.className = 'crumb-sep';
    sep.textContent = '/';
    promptPath.appendChild(sep);

    const targetPath = '/' + parts.slice(0, idx + 1).join('/');
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'crumb-btn';
    btn.textContent = seg;
    btn.onclick = () => executeCommand(`cd ${targetPath.includes(' ') ? `"${targetPath}"` : targetPath}`);
    promptPath.appendChild(btn);
  });
}

async function refreshStatusAndFiles() {
  const tab = activeTab();
  if (!tab || tab.kind === 'doc') return;

  // Update CPU/RAM micro-metrics in top bar
  invoke('get_system_metrics', { tabId: tab.sshMode ? tab.id : null })
    .then((m) => {
      if (m?.label) {
        procMetrics.textContent = m.label;
        procMetrics.classList.remove('hidden');
      } else {
        procMetrics.classList.add('hidden');
      }
    })
    .catch(() => {});

  if (tab.sshMode) {
    renderBreadcrumbs(tab);
    promptGit.classList.add('hidden');
    promptWg.classList.add('hidden');
    invoke('ssh_ping_latency', { tabId: tab.id })
      .then((ms) => {
        if (typeof ms === 'number') {
          promptLatency.textContent = `${ms}ms`;
          promptLatency.className = `prompt-latency ${ms < 80 ? 'good' : ms < 200 ? 'warn' : 'bad'}`;
        } else {
          promptLatency.classList.add('hidden');
        }
      })
      .catch(() => promptLatency.classList.add('hidden'));
    renderTabs();
    refreshFileTree();
    return;
  }

  promptLatency.classList.add('hidden');
  const st = await invoke('get_status', { cwd: tab.cwd });
  tab.cwdShort = st.cwd_short;
  renderBreadcrumbs(tab);

  if (st.git_branch) {
    promptGit.textContent = `git:${st.git_branch}${st.git_dirty ? '*' : ''}`;
    promptGit.classList.remove('hidden');
  } else {
    promptGit.classList.add('hidden');
  }

  if (st.docker_up > 0) {
    dockerCount.textContent = String(st.docker_up);
    dockerCount.classList.remove('hidden');
  } else {
    dockerCount.classList.add('hidden');
  }

  wireguardActive = st.wireguard_active;
  promptWg.classList.toggle('hidden', !st.wireguard_active);
  renderTabs();
  refreshFileTree();
  refreshSidebarExtras();
}

function getGhost() {
  const tab = activeTab();
  const val = cmdInput.value;
  if (!tab || !val) return '';
  for (let i = tab.history.length - 1; i >= 0; i--) {
    if (tab.history[i].startsWith(val) && tab.history[i].length > val.length) {
      return tab.history[i].slice(val.length);
    }
  }
  return '';
}

async function renderHighlight() {
  const tab = activeTab();
  const val = cmdInput.value;
  const evalRes = await invoke('evaluate_input', {
    input: val,
    cwd: tab?.cwd || homeDir,
  });

  const firstWord = val.trimStart().split(/\s+/)[0] || '';
  let html = '';
  if (val.length > 0 && firstWord) {
    const idx = val.indexOf(firstWord);
    const prefix = val.slice(0, idx);
    const rest = val.slice(idx + firstWord.length);
    const cls =
      evalRes.status === 'sigil'
        ? 'tok-sigil'
        : evalRes.status === 'valid'
          ? 'tok-valid'
          : evalRes.status === 'incomplete'
            ? 'tok-incomplete'
            : 'tok-invalid';
    html = `${escapeHtml(prefix)}<span class="${cls}">${escapeHtml(firstWord)}</span><span class="tok-rest">${escapeHtml(rest)}</span>`;
  }

  acCandidates = evalRes.candidates || [];
  acIdx = 0;
  renderAcPopover();

  const ghost = getGhost();
  if (ghost) {
    html += `<span class="tok-ghost">${escapeHtml(ghost)}</span>`;
  } else if (acCandidates.length > 0) {
    const curTok = val.endsWith(' ') ? '' : (val.split(/\s+/).pop() || '');
    const cand = acCandidates[0];
    if (cand.startsWith(curTok) && cand.length > curTok.length) {
      html += `<span class="tok-ghost">${escapeHtml(cand.slice(curTok.length))}</span>`;
    }
  }
  inputHighlight.innerHTML = html;
}

function renderAcPopover() {
  if (!cmdInput.value || acCandidates.length === 0) {
    acPopover.classList.add('hidden');
    return;
  }
  acPopover.innerHTML = '';
  acCandidates.slice(0, 6).forEach((cand, i) => {
    const div = document.createElement('div');
    div.className = `ac-item ${i === acIdx ? 'selected' : ''}`;
    div.innerHTML = `<span>${escapeHtml(cand)}</span><span style="color:var(--text-muted);font-size:10.5px">Tab</span>`;
    div.onmousedown = (e) => {
      e.preventDefault();
      applyCompletion(cand);
    };
    acPopover.appendChild(div);
  });
  acPopover.classList.remove('hidden');
}

function applyCompletion(candidate) {
  const val = cmdInput.value;
  if (val.endsWith(' ')) {
    cmdInput.value = val + candidate;
  } else {
    const lastSpace = val.lastIndexOf(' ');
    cmdInput.value = lastSpace === -1 ? candidate : `${val.slice(0, lastSpace + 1)}${candidate}`;
  }
  acCandidates = [];
  acPopover.classList.add('hidden');
  renderHighlight();
  cmdInput.focus();
}

function createBlock(tab, command, running = true) {
  if (emptyHint.parentElement === blocksViewport) emptyHint.remove();
  const id = nextBlockId++;
  const el = document.createElement('article');
  el.className = `cmd-block ${running ? 'running' : ''}`;
  const cwdLabel = tab.sshMode ? `ssh:${tab.remoteCwd}` : tab.cwdShort;
  el.innerHTML = `
    <div class="block-header">
      <div class="block-meta">
        <span class="block-cwd">${escapeHtml(cwdLabel)}</span>
        <span class="block-cmd">${escapeHtml(command)}</span>
      </div>
      <div class="block-actions">
        <button type="button" class="blk-btn" data-act="copy-cmd">${t('block.cmd')}</button>
        <button type="button" class="blk-btn" data-act="copy-out">${t('block.out')}</button>
        <button type="button" class="blk-btn" data-act="copy-both">${t('block.all')}</button>
        <button type="button" class="blk-btn" data-act="snip">${t('block.snip')}</button>
        <button type="button" class="blk-btn" data-act="rerun">↻</button>
        <button type="button" class="blk-btn" data-act="fold">▾</button>
        <span class="status-badge run">…</span>
      </div>
    </div>
    <pre class="block-output"></pre>
  `;

  const outputEl = el.querySelector('.block-output');
  const badgeEl = el.querySelector('.status-badge');

  el.addEventListener('click', async (ev) => {
    const btn = ev.target.closest('[data-act]');
    if (!btn) return;
    const act = btn.dataset.act;
    if (act === 'copy-cmd') {
      await navigator.clipboard.writeText(command);
      showToast(t('toast.cmd_copied'));
    } else if (act === 'copy-out') {
      await navigator.clipboard.writeText(stripAnsi(outputEl.textContent || ''));
      showToast(t('toast.out_copied'));
    } else if (act === 'copy-both') {
      const out = stripAnsi(outputEl.textContent || '');
      await navigator.clipboard.writeText(`$ ${command}\n${out}`);
      showToast(t('toast.all_copied'));
    } else if (act === 'snip') {
      openSaveSnipDialog(command);
    } else if (act === 'rerun') {
      executeCommand(command);
    } else if (act === 'fold') {
      el.classList.toggle('collapsed');
      btn.textContent = el.classList.contains('collapsed') ? '▸' : '▾';
    }
  });

  tab.blocksEl.appendChild(el);
  tab.blocks.set(id, { el, outputEl, badgeEl, command, startedAt: Date.now() });
  blockOwner.set(id, tab.id);
  blocksViewport.scrollTop = blocksViewport.scrollHeight;
  return id;
}

function finishBlock(id, exitCode, durationMs, staticText = null) {
  const tabId = blockOwner.get(id);
  const tab = tabs.get(tabId);
  const b = tab?.blocks.get(id);
  if (!b) return;
  if (staticText !== null) b.outputEl.innerHTML = ansiToHtml(staticText);
  b.el.classList.remove('running');
  if (exitCode !== 0) b.el.classList.add('failed');
  b.badgeEl.className = `status-badge ${exitCode === 0 ? 'ok' : 'err'}`;
  b.badgeEl.textContent = `${exitCode === 0 ? '0' : exitCode} · ${durationMs}ms`;
  if (tab.runningBlockId === id) {
    tab.runningBlockId = null;
    tab.activeCmd = '';
    renderTabs();
    announce(`${b.command} exit ${exitCode}`);
  }
  if (tab.id === activeTabId) blocksViewport.scrollTop = blocksViewport.scrollHeight;
}

async function enterInteractivePty(tab, command, label = null, sshSpec = null, remoteInteractive = false) {
  tab.ptyActive = true;
  tab.activeCmd = command;
  tab.ptyLabel = label || command;
  if (sshSpec) {
    tab.sshMode = true;
    tab.sshAlias = sshSpec.alias || '';
    tab.remoteCwd = '~';
  }

  if (!tab.term) {
    const pane = document.createElement('div');
    pane.className = 'pty-host-pane';
    ptyHosts.appendChild(pane);
    const presetMeta = THEME_PRESETS[appSettings?.theme_preset] || THEME_PRESETS['macos-graphite'];
    const term = new Terminal({
      fontFamily: `"${appSettings?.font_family || 'SF Mono'}", Menlo, Monaco, monospace`,
      fontSize: appSettings?.terminal_font_size || 13,
      lineHeight: 1.2,
      scrollback: 5000,
      cursorBlink: !appSettings?.reduced_motion,
      theme: {
        background: presetMeta.ptyBg,
        foreground: appSettings?.text_primary || presetMeta.text_primary,
        cursor: appSettings?.accent_color || presetMeta.accent_color,
      },
    });
    const fitAddon = new FitAddon();
    term.loadAddon(fitAddon);
    term.open(pane);
    term.onData((data) => invoke('pty_write', { tabId: tab.id, data }));
    tab.term = term;
    tab.fitAddon = fitAddon;
    tab.ptyPane = pane;
  }

  switchTab(tab.id);
  tab.term.reset();
  // Wait 2 animation frames so ptyStage layout settles before fitting cols/rows
  await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  tab.fitAddon.fit();
  tab.term.focus();

  if (remoteInteractive) {
    await invoke('run_remote_interactive_pty', {
      tabId: tab.id,
      command,
      remoteCwd: tab.remoteCwd,
      cwd: tab.cwd,
      cols: tab.term.cols,
      rows: tab.term.rows,
    });
  } else if (sshSpec) {
    await invoke('ssh_pty_start', {
      tabId: tab.id,
      destination: sshSpec.destination,
      port: sshSpec.port,
      keyPath: sshSpec.key_path || null,
      extraArgs: sshSpec.extra_args || null,
      cwd: tab.cwd,
      cols: tab.term.cols,
      rows: tab.term.rows,
    });

    // Poll ControlMaster until authenticated, then switch automatically to Remote Blocks UI
    const pollId = setInterval(async () => {
      if (!tabs.has(tab.id) || !tab.ptyActive || !tab.sshMode) {
        clearInterval(pollId);
        return;
      }
      const ready = await invoke('ssh_check_ready', { tabId: tab.id });
      if (ready) {
        clearInterval(pollId);
        tab.ptyActive = false;
        tab.ptyLabel = '';
        const id = createBlock(tab, `ssh @${tab.sshAlias}`, false);
        finishBlock(id, 0, 0, `Conectado a @${tab.sshAlias} ('exit' para desconectar)`);
        if (tab.id === activeTabId) switchTab(tab.id);
        else renderTabs();
      }
    }, 650);
  } else {
    await invoke('pty_start', {
      tabId: tab.id,
      command,
      cwd: tab.cwd,
      cols: tab.term.cols,
      rows: tab.term.rows,
    });
  }
}

async function executeCommand(raw) {
  const tab = activeTab();
  const trimmed = raw.trim();
  if (!tab || !trimmed) return;
  if (tab.history[tab.history.length - 1] !== trimmed) tab.history.push(trimmed);
  tab.histIdx = -1;

  if (trimmed === 'clear') {
    tab.blocksEl.innerHTML = '';
    tab.blocks.clear();
    blocksViewport.appendChild(emptyHint);
    return;
  }

  if (trimmed === 'preview' || trimmed.startsWith('preview ')) {
    const rawTarget = trimmed.slice(7).trim();
    if (!rawTarget) return;
    const base = tab.sshMode ? tab.remoteCwd : tab.cwd;
    const full = rawTarget.startsWith('/') || rawTarget.startsWith('~')
      ? rawTarget
      : (base === '/' ? `/${rawTarget}` : `${base}/${rawTarget}`);
    openDocTab(full, tab.sshMode ? tab.id : null);
    return;
  }

  if (trimmed === 'ports') {
    openPortsDialog();
    return;
  }

  if (trimmed === 'cd' || trimmed.startsWith('cd ')) {
    const target = trimmed.slice(2).trim();
    const id = createBlock(tab, trimmed, false);
    try {
      tab.cwd = await invoke('resolve_cd', { target, cwd: tab.cwd });
      finishBlock(id, 0, 0, '');
      refreshStatusAndFiles();
    } catch (e) {
      finishBlock(id, 1, 0, String(e));
    }
    return;
  }

  if (trimmed === 'z' || trimmed.startsWith('z ')) {
    const fragment = trimmed.slice(1).trim();
    const id = createBlock(tab, trimmed, false);
    try {
      tab.cwd = await invoke('resolve_z', { fragment, cwd: tab.cwd });
      finishBlock(id, 0, 0, tab.cwd);
      refreshStatusAndFiles();
    } catch (e) {
      finishBlock(id, 1, 0, String(e));
    }
    return;
  }

  if (trimmed.startsWith('snip ""')) {
    const prev = tab.history.length >= 2 ? tab.history[tab.history.length - 2] : '';
    const id = createBlock(tab, trimmed, false);
    if (!prev) {
      finishBlock(id, 1, 0, 'No hay comando previo en esta pestaña.');
      return;
    }
    const aliasMatch = trimmed.match(/(?:-a|--alias)\s+(\S+)/);
    const tagsMatch = trimmed.match(/(?:-t|--tags)\s+(\S+)/);
    try {
      const saved = await invoke('save_snippet', {
        alias: aliasMatch ? aliasMatch[1] : null,
        payload: prev,
        tags: tagsMatch ? tagsMatch[1] : '',
        isSsh: false,
        keyPath: null,
      });
      finishBlock(id, 0, 0, `Guardado '${saved}': ${prev}`);
    } catch (e) {
      finishBlock(id, 1, 0, String(e));
    }
    return;
  }

  if (trimmed.startsWith('@')) {
    const parts = trimmed.slice(1).trim().split(/\s+/);
    const alias = parts[0];
    const extra = parts.slice(1).join(' ');
    const hosts = await invoke('list_ssh_hosts', { wireguardActive });
    const found = hosts.find((h) => h.alias === alias);
    if (found) {
      launchSshHost(tab, found, extra);
    } else {
      const id = createBlock(tab, trimmed, false);
      finishBlock(id, 1, 0, `Host SSH '@${alias}' no encontrado.`);
    }
    return;
  }

  if (trimmed.startsWith('!')) {
    const alias = trimmed.slice(1).trim().split(/\s+/)[0];
    const snippets = await invoke('list_snippets');
    const found = snippets.find((s) => s.alias === alias);
    if (found) executeCommand(found.payload);
    else {
      const id = createBlock(tab, trimmed, false);
      finishBlock(id, 1, 0, `Snippet '!${alias}' no encontrado.`);
    }
    return;
  }

  if (tab.sshMode) {
    if (trimmed === 'exit') {
      await invoke('ssh_disconnect', { tabId: tab.id });
      const prevAlias = tab.sshAlias;
      tab.sshMode = false;
      tab.sshAlias = '';
      tab.remoteCwd = '~';
      const id = createBlock(tab, 'exit', false);
      finishBlock(id, 0, 0, `Desconectado de @${prevAlias}`);
      refreshStatusAndFiles();
      return;
    }

    if (trimmed === 'cd' || trimmed.startsWith('cd ')) {
      const target = trimmed.slice(2).trim();
      const id = createBlock(tab, trimmed, false);
      try {
        tab.remoteCwd = await invoke('resolve_remote_cd', {
          tabId: tab.id,
          target,
          remoteCwd: tab.remoteCwd,
        });
        finishBlock(id, 0, 0, '');
        refreshStatusAndFiles();
      } catch (e) {
        finishBlock(id, 1, 0, String(e));
      }
      return;
    }

    const interactive = await invoke('is_interactive_command', { command: trimmed });
    if (interactive) {
      await enterInteractivePty(tab, trimmed, `ssh:${tab.sshAlias} · ${trimmed}`, null, true);
      return;
    }

    const id = createBlock(tab, trimmed, true);
    tab.runningBlockId = id;
    tab.activeCmd = trimmed;
    renderTabs();
    await invoke('run_remote_block_command', {
      tabId: tab.id,
      blockId: id,
      command: trimmed,
      remoteCwd: tab.remoteCwd,
    });
    return;
  }

  const interactive = await invoke('is_interactive_command', { command: trimmed });
  if (interactive) {
    await enterInteractivePty(tab, trimmed);
    return;
  }

  const id = createBlock(tab, trimmed, true);
  tab.runningBlockId = id;
  tab.activeCmd = trimmed;
  renderTabs();
  await invoke('run_block_command', { blockId: id, command: trimmed, cwd: tab.cwd });
}

async function launchSshHost(tab, host, extra = '') {
  const combinedExtra = [host.extra_args, extra].filter(Boolean).join(' ') || null;
  const connectedDirect = await invoke('ssh_connect_direct', {
    tabId: tab.id,
    destination: host.destination,
    port: host.port || 22,
    keyPath: host.key_path || null,
    extraArgs: combinedExtra,
  });

  if (connectedDirect) {
    tab.sshMode = true;
    tab.sshAlias = host.alias;
    tab.remoteCwd = '~';
    const id = createBlock(tab, `ssh @${host.alias}`, false);
    finishBlock(id, 0, 0, `Conectado a @${host.alias} (${host.destination}) ('exit' para desconectar)`);
    switchTab(tab.id);
    return;
  }

  // Fallback to PTY auth (e.g., server asks for password) — auto-switches to Blocks once authenticated
  await enterInteractivePty(
    tab,
    `ssh ${host.destination}`,
    `Autenticando ssh:@${host.alias}…`,
    {
      alias: host.alias,
      destination: host.destination,
      port: host.port || 22,
      key_path: host.key_path || null,
      extra_args: combinedExtra,
    }
  );
}

function openSaveSnipDialog(command, existing = null) {
  editingSnipOldAlias = existing ? existing.alias : null;
  saveSnipTitle.textContent = existing ? `Editar '${existing.alias}'` : 'Guardar en Snipnote';
  const suggested = existing
    ? existing.alias
    : (command.trim().split(/\s+/)[0]?.replace(/[^a-zA-Z0-9_-]/g, '').toLowerCase() || 'snippet');
  saveSnipAlias.value = suggested;
  saveSnipTags.value = existing ? existing.tags : '';
  saveSnipPayloadInput.value = existing ? existing.payload : command;
  saveSnipDialog.showModal();
  saveSnipAlias.select();
}

saveSnipForm.addEventListener('submit', async (e) => {
  e.preventDefault();
  const alias = saveSnipAlias.value.trim();
  const payload = saveSnipPayloadInput.value.trim();
  if (!alias || !payload) return;
  try {
    const saved = await invoke('save_snippet', {
      alias,
      oldAlias: editingSnipOldAlias,
      payload,
      tags: saveSnipTags.value.trim(),
      isSsh: false,
      keyPath: null,
      port: null,
      extraArgs: null,
    });
    saveSnipDialog.close();
    showToast(`Guardado '${saved}'`);
    if (snipDialog.open) {
      currentSnippets = await invoke('list_snippets');
      renderSnipList();
    }
  } catch (err) {
    showToast(`Error: ${err}`);
  }
});

async function openDockerDialog() {
  dockerSearch.value = '';
  selectedContainerIdx = 0;
  dockerDialog.showModal();
  dockerSearch.focus();
  await loadDockerContainers();
}

async function loadDockerContainers() {
  const tab = activeTab();
  try {
    currentContainers = await invoke('list_docker_containers', {
      tabId: tab?.sshMode ? tab.id : null,
    });
    dockerStatusMsg.textContent = `${tab?.sshMode ? '[SSH] ' : ''}${currentContainers.length} contenedores`;
    renderDockerList();
  } catch (err) {
    currentContainers = [];
    dockerList.innerHTML = '';
    dockerDetail.textContent = String(err);
    dockerStatusMsg.textContent = tab?.sshMode ? 'Docker remoto no disponible' : 'Docker no disponible';
  }
}

function renderDockerList() {
  const q = dockerSearch.value.trim().toLowerCase();
  const filtered = currentContainers.filter(
    (c) =>
      !q ||
      c.name.toLowerCase().includes(q) ||
      c.image.toLowerCase().includes(q) ||
      c.state.toLowerCase().includes(q)
  );
  dockerList.innerHTML = '';
  if (filtered.length === 0) {
    dockerDetail.textContent = 'Sin contenedores que coincidan.';
    return;
  }
  if (selectedContainerIdx >= filtered.length) selectedContainerIdx = 0;
  filtered.forEach((c, idx) => {
    const li = document.createElement('li');
    li.className = `item-row ${idx === selectedContainerIdx ? 'selected' : ''}`;
    const dotColor = c.state === 'running' ? 'var(--sem-green)' : 'var(--text-muted)';
    li.innerHTML = `<span><span style="color:${dotColor}">●</span> <strong>${escapeHtml(c.name)}</strong></span><span style="color:var(--text-muted);font-size:11px">${escapeHtml(c.state)}</span>`;
    li.onclick = () => {
      selectedContainerIdx = idx;
      renderDockerList();
    };
    dockerList.appendChild(li);
  });

  const sel = filtered[selectedContainerIdx];
  dockerDetail.innerHTML = `
    <div><strong>Nombre:</strong> ${escapeHtml(sel.name)}</div>
    <div><strong>ID:</strong> ${escapeHtml(sel.short_id)}</div>
    <div><strong>Imagen:</strong> ${escapeHtml(sel.image)}</div>
    <div><strong>Estado:</strong> ${escapeHtml(sel.status)}</div>
    <div><strong>Creado:</strong> ${escapeHtml(sel.running_for)}</div>
    <div><strong>Puertos:</strong> ${escapeHtml(sel.ports || 'ninguno')}</div>
    <div class="docker-actions-row">
      <button type="button" class="btn-primary" id="dkExecBtn">Exec sh</button>
      <button type="button" class="btn-secondary" id="dkLogsBtn">Logs</button>
      <button type="button" class="btn-secondary" id="dkToggleBtn">${sel.state === 'running' ? 'Stop' : 'Start'}</button>
      <button type="button" class="btn-secondary" id="dkRestartBtn">Restart</button>
    </div>
  `;
  document.getElementById('dkExecBtn').onclick = () => {
    dockerDialog.close();
    const tab = activeTab();
    if (!tab) return;
    if (tab.sshMode) {
      invoke('pty_write', { tabId: tab.id, data: `docker exec -it ${sel.name} sh\n` });
      tab.term?.focus();
    } else {
      enterInteractivePty(tab, `docker exec -it ${sel.name} sh`, `docker:${sel.name}`);
    }
  };
  document.getElementById('dkLogsBtn').onclick = () => {
    dockerDialog.close();
    const tab = activeTab();
    if (tab?.sshMode) {
      invoke('pty_write', { tabId: tab.id, data: `docker logs --tail 80 ${sel.name}\n` });
      tab.term?.focus();
    } else {
      executeCommand(`docker logs --tail 80 ${sel.name}`);
    }
  };
  document.getElementById('dkToggleBtn').onclick = async () => {
    const tab = activeTab();
    await invoke('docker_action', {
      id: sel.id,
      action: sel.state === 'running' ? 'stop' : 'start',
      tabId: tab?.sshMode ? tab.id : null,
    });
    await loadDockerContainers();
    refreshStatusAndFiles();
  };
  document.getElementById('dkRestartBtn').onclick = async () => {
    const tab = activeTab();
    await invoke('docker_action', {
      id: sel.id,
      action: 'restart',
      tabId: tab?.sshMode ? tab.id : null,
    });
    await loadDockerContainers();
    refreshStatusAndFiles();
  };
}

async function openProcDialog() {
  procSearch.value = '';
  procDialog.showModal();
  procSearch.focus();
  await loadProcesses();
}

async function loadProcesses() {
  const tab = activeTab();
  currentProcesses = await invoke('list_processes', {
    tabId: tab?.sshMode ? tab.id : null,
  });
  procSummary.textContent = `${tab?.sshMode ? '[SSH] ' : ''}${currentProcesses.length} procesos mostrados`;
  renderProcTable();
}

function renderProcTable() {
  const q = procSearch.value.trim().toLowerCase();
  const filtered = currentProcesses.filter(
    (p) => !q || p.command.toLowerCase().includes(q) || p.pid.includes(q)
  );
  procTbody.innerHTML = '';
  filtered.forEach((p) => {
    const cpuVal = Math.min(100, parseFloat(p.cpu) || 0);
    const memVal = Math.min(100, parseFloat(p.mem) || 0);
    const tr = document.createElement('tr');
    tr.innerHTML = `
      <td>${escapeHtml(p.pid)}</td>
      <td><strong>${escapeHtml(p.command)}</strong></td>
      <td><span class="meter-wrap"><span class="meter-bar"><span class="meter-fill" style="width:${cpuVal}%"></span></span>${escapeHtml(p.cpu)}%</span></td>
      <td><span class="meter-wrap"><span class="meter-bar"><span class="meter-fill" style="width:${memVal}%;background:var(--sem-cyan)"></span></span>${escapeHtml(p.mem)}%</span></td>
      <td>${escapeHtml(p.elapsed)}</td>
      <td><button type="button" class="blk-btn" style="opacity:1">Kill</button></td>
    `;
    tr.querySelector('button').onclick = async () => {
      const tab = activeTab();
      await invoke('kill_port_pid', {
        pid: p.pid,
        force: false,
        tabId: tab?.sshMode ? tab.id : null,
      });
      showToast(`SIGTERM enviado a ${p.command} (${p.pid})`);
      await loadProcesses();
    };
    procTbody.appendChild(tr);
  });
}

// Modals
async function openSnipDialog() {
  currentSnippets = await invoke('list_snippets');
  selectedSnipIdx = 0;
  snipSearch.value = '';
  renderSnipList();
  snipDialog.showModal();
  snipSearch.focus();
}

function renderSnipList() {
  const q = snipSearch.value.trim().toLowerCase();
  const filtered = currentSnippets.filter(
    (s) => !q || s.alias.toLowerCase().includes(q) || s.payload.toLowerCase().includes(q) || s.tags.toLowerCase().includes(q)
  );
  snipList.innerHTML = '';
  if (filtered.length === 0) {
    snipPreview.textContent = 'Sin snippets aún. Presiona "+ Nuevo" o el botón Snip en un bloque.';
    snipEditBtn.classList.add('hidden');
    snipDelBtn.classList.add('hidden');
    return;
  }
  if (selectedSnipIdx >= filtered.length) selectedSnipIdx = 0;
  filtered.forEach((s, idx) => {
    const li = document.createElement('li');
    li.className = `item-row ${idx === selectedSnipIdx ? 'selected' : ''}`;
    li.innerHTML = `<span><strong>${escapeHtml(s.alias)}</strong></span><span style="color:var(--text-muted);font-size:11px">${escapeHtml(s.tags || s.kind)}</span>`;
    li.onclick = () => {
      selectedSnipIdx = idx;
      renderSnipList();
    };
    snipList.appendChild(li);
  });
  const sel = filtered[selectedSnipIdx];
  snipPreview.textContent = `${sel.alias}${sel.tags ? `  [${sel.tags}]` : ''}\n\n${sel.payload}`;
  snipEditBtn.classList.remove('hidden');
  snipDelBtn.classList.remove('hidden');

  snipEditBtn.onclick = () => openSaveSnipDialog(sel.payload, sel);
  snipDelBtn.onclick = async () => {
    await invoke('delete_snippet', { alias: sel.alias });
    showToast(`Eliminado '${sel.alias}'`);
    currentSnippets = await invoke('list_snippets');
    renderSnipList();
  };
  snipInjectBtn.onclick = async () => {
    const tab = activeTab();
    snipDialog.close();
    if (tab?.ptyActive) {
      await invoke('pty_write', { tabId: tab.id, data: sel.payload });
      tab.term?.focus();
    } else {
      cmdInput.value = sel.payload;
      renderHighlight();
      cmdInput.focus();
    }
  };
}

snipNewBtn.onclick = () => openSaveSnipDialog('');

async function openSshDialog() {
  currentSshHosts = await invoke('list_ssh_hosts', { wireguardActive });
  selectedSshIdx = 0;
  sshSearch.value = '';
  renderSshList();
  sshDialog.showModal();
  sshSearch.focus();
}

async function openSshFormDialog(existing = null) {
  editingSshOldAlias = existing ? existing.alias : null;
  sshFormTitle.textContent = existing ? `Editar host '${existing.alias}'` : 'Nuevo Host SSH';
  sshAliasInput.value = existing ? existing.alias : '';
  sshPortInput.value = existing ? String(existing.port || 22) : '22';
  sshDestInput.value = existing ? existing.destination : '';
  sshKeyPathInput.value = existing?.key_path || '';
  sshExtraInput.value = existing?.extra_args || '';
  sshTagsInput.value = existing?.is_wireguard ? 'wireguard' : '';

  const keys = await invoke('list_ssh_keys');
  sshKeySelect.innerHTML = '<option value="">[ Sin llave / usar contraseña en TTY o ssh-agent ]</option>';
  keys.forEach((k) => {
    const opt = document.createElement('option');
    opt.value = k;
    opt.textContent = k;
    if (existing?.key_path === k) opt.selected = true;
    sshKeySelect.appendChild(opt);
  });
  sshKeySelect.onchange = () => {
    sshKeyPathInput.value = sshKeySelect.value;
  };

  sshFormDialog.showModal();
  sshAliasInput.focus();
}

sshNewBtn.onclick = () => openSshFormDialog(null);

sshHostForm.addEventListener('submit', async (e) => {
  e.preventDefault();
  const alias = sshAliasInput.value.trim();
  const destination = sshDestInput.value.trim();
  const port = parseInt(sshPortInput.value, 10) || 22;
  const keyPath = sshKeyPathInput.value.trim() || null;
  const extraArgs = sshExtraInput.value.trim() || null;
  const tags = sshTagsInput.value.trim();
  if (!alias || !destination) return;

  try {
    await invoke('save_snippet', {
      alias,
      oldAlias: editingSshOldAlias,
      payload: destination,
      tags,
      isSsh: true,
      keyPath,
      port,
      extraArgs,
    });
    sshFormDialog.close();
    showToast(`Host '@${alias}' guardado`);
    currentSshHosts = await invoke('list_ssh_hosts', { wireguardActive });
    renderSshList();
  } catch (err) {
    showToast(`Error: ${err}`);
  }
});

function renderSshList() {
  const q = sshSearch.value.trim().toLowerCase();
  const filtered = currentSshHosts.filter(
    (h) => !q || h.alias.toLowerCase().includes(q) || h.destination.toLowerCase().includes(q)
  );
  sshList.innerHTML = '';
  if (filtered.length === 0) {
    sshDetailPane.textContent = 'Sin hosts guardados. Presiona "+ Nuevo host" para agregar uno.';
    return;
  }
  if (selectedSshIdx >= filtered.length) selectedSshIdx = 0;

  filtered.forEach((h, idx) => {
    const li = document.createElement('li');
    li.className = `item-row ${idx === selectedSshIdx ? 'selected' : ''}`;
    const wgTag = h.is_wireguard ? '<span style="color:var(--sem-green)">[WG]</span> ' : '';
    const keyInfo = h.key_path ? h.key_path.split('/').pop() : 'contraseña/agent';
    li.innerHTML = `<span>${wgTag}<strong>@${escapeHtml(h.alias)}</strong></span><span style="color:var(--text-muted);font-size:11px">${escapeHtml(keyInfo)}</span>`;
    li.onclick = () => {
      selectedSshIdx = idx;
      renderSshList();
    };
    li.ondblclick = () => connectSshItem(h);
    sshList.appendChild(li);
  });

  const sel = filtered[selectedSshIdx];
  const permNote = sel.key_path
    ? (sel.key_safe === false ? ' (⚠ permisos abiertos — se corregirá a 0600)' : ' (0600 ok)')
    : ' (pedirá contraseña en TTY o ssh-agent)';
  sshDetailPane.innerHTML = `
    <div><strong>Alias:</strong> @${escapeHtml(sel.alias)}</div>
    <div><strong>Destino:</strong> ${escapeHtml(sel.destination)}</div>
    <div><strong>Puerto:</strong> ${sel.port}</div>
    <div><strong>Llave:</strong> ${escapeHtml(sel.key_path || 'ninguna')}${escapeHtml(permNote)}</div>
    <div><strong>Flags:</strong> ${escapeHtml(sel.extra_args || 'ninguno')}</div>
    <div><strong>Origen:</strong> ${sel.from_db ? 'Snipnote DB' : '~/.ssh/config'}</div>
    <div class="docker-actions-row">
      <button type="button" class="btn-primary" id="sshConnectBtn">Conectar</button>
      <button type="button" class="btn-secondary" id="sshEditBtn">Editar</button>
      ${sel.from_db ? '<button type="button" class="btn-danger" id="sshDelBtn">Eliminar</button>' : ''}
    </div>
  `;
  document.getElementById('sshConnectBtn').onclick = () => connectSshItem(sel);
  document.getElementById('sshEditBtn').onclick = () => openSshFormDialog(sel);
  const delBtn = document.getElementById('sshDelBtn');
  if (delBtn) {
    delBtn.onclick = async () => {
      await invoke('delete_snippet', { alias: sel.alias });
      showToast(`Host '@${sel.alias}' eliminado`);
      currentSshHosts = await invoke('list_ssh_hosts', { wireguardActive });
      renderSshList();
    };
  }
}

async function connectSshItem(h) {
  const tab = activeTab();
  if (!tab) return;
  if (h.key_path && h.key_safe === false) {
    if (confirm(`La llave ${h.key_path} tiene permisos abiertos. ¿Aplicar chmod 600?`)) {
      await invoke('fix_ssh_key_perms', { path: h.key_path });
    }
  }
  sshDialog.close();
  launchSshHost(tab, h);
}

async function openPortsDialog() {
  const tab = activeTab();
  currentPorts = await invoke('list_ports', {
    tabId: tab?.sshMode ? tab.id : null,
  });
  portsSearch.value = '';
  renderPortsTable();
  portsDialog.showModal();
  portsSearch.focus();
}

function renderPortsTable() {
  const q = portsSearch.value.trim().toLowerCase();
  const filtered = currentPorts.filter(
    (p) => !q || p.port.includes(q) || p.process.toLowerCase().includes(q) || p.pid.includes(q)
  );
  portsTbody.innerHTML = '';
  filtered.forEach((p) => {
    const tr = document.createElement('tr');
    tr.innerHTML = `
      <td><strong>:${escapeHtml(p.port)}</strong></td>
      <td>${escapeHtml(p.proto)}</td>
      <td>${escapeHtml(p.pid)}</td>
      <td>${escapeHtml(p.process)}</td>
      <td>${escapeHtml(p.address)}</td>
      <td><button type="button" class="blk-btn" style="opacity:1">Kill</button></td>
    `;
    tr.querySelector('button').onclick = async () => {
      const tab = activeTab();
      await invoke('kill_port_pid', {
        pid: p.pid,
        force: false,
        tabId: tab?.sshMode ? tab.id : null,
      });
      showToast(`SIGTERM enviado a PID ${p.pid}`);
      currentPorts = await invoke('list_ports', { tabId: tab?.sshMode ? tab.id : null });
      renderPortsTable();
    };
    portsTbody.appendChild(tr);
  });
}

// UI Bindings
document.querySelector('.titlebar').addEventListener('dblclick', (e) => {
  if (e.target.closest('button, .tab-item')) return;
  getCurrentWindow().toggleMaximize();
});

document.getElementById('btnToggleSidebar').onclick = () => fileSidebar.classList.toggle('hidden');
document.getElementById('btnNewTab').onclick = () => createTab(activeTab()?.cwd || homeDir);
document.getElementById('btnDirUp').onclick = async (e) => {
  e.preventDefault();
  e.stopPropagation();
  const tab = activeTab();
  if (!tab) return;
  if (tab.sshMode) {
    if (tab.remoteCwd === '~' || tab.remoteCwd === '/') {
      tab.remoteCwd = '/';
    } else {
      const parts = tab.remoteCwd.split('/').filter(Boolean);
      parts.pop();
      tab.remoteCwd = parts.length ? `/${parts.join('/')}` : '/';
    }
    refreshFileTree();
    return;
  }
  try {
    tab.cwd = await invoke('resolve_cd', { target: '..', cwd: tab.cwd });
    refreshStatusAndFiles();
  } catch {}
};
btnToggleHidden.onclick = (e) => {
  e.preventDefault();
  e.stopPropagation();
  showHiddenFiles = !showHiddenFiles;
  btnToggleHidden.classList.toggle('active', showHiddenFiles);
  refreshFileTree();
};

// Collapsible & resizable sidebar sections
for (const hdr of document.querySelectorAll('.sidebar-header[data-sec]')) {
  const toggleSec = (e) => {
    if (e.target.closest('button')) return;
    const sec = document.getElementById(hdr.dataset.sec);
    if (!sec) return;
    const nextOpen = !sec.classList.contains('is-open');
    sec.classList.toggle('is-open', nextOpen);
    hdr.setAttribute('aria-expanded', String(nextOpen));
    document.querySelectorAll('.sidebar-section').forEach((s) => {
      s.style.flex = '';
    });
  };
  hdr.addEventListener('click', toggleSec);
  hdr.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      toggleSec(e);
    }
  });
}

for (const resizer of document.querySelectorAll('.sidebar-resizer')) {
  resizer.addEventListener('pointerdown', (startEv) => {
    const above = document.getElementById(resizer.dataset.above);
    const below = document.getElementById(resizer.dataset.below);
    if (!above || !below || !above.classList.contains('is-open') || !below.classList.contains('is-open')) return;

    startEv.preventDefault();
    resizer.classList.add('dragging');
    const startY = startEv.clientY;
    const aboveH = above.getBoundingClientRect().height;
    const belowH = below.getBoundingClientRect().height;
    const total = aboveH + belowH;

    const onMove = (moveEv) => {
      const dy = moveEv.clientY - startY;
      const nextAbove = Math.max(64, Math.min(total - 64, aboveH + dy));
      const nextBelow = total - nextAbove;
      above.style.flex = `0 0 ${nextAbove}px`;
      below.style.flex = `0 0 ${nextBelow}px`;
    };

    const onUp = () => {
      resizer.classList.remove('dragging');
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  });
}

docRefreshBtn.onclick = () => {
  const tab = activeTab();
  if (tab?.kind === 'doc') renderDocTab(tab, true);
};

promptGit.onclick = async (e) => {
  e.stopPropagation();
  const tab = activeTab();
  if (!tab || tab.sshMode) return;
  if (!gitPopover.classList.contains('hidden')) {
    gitPopover.classList.add('hidden');
    return;
  }
  const files = await invoke('get_git_status_files', { cwd: tab.cwd });
  gitPopover.innerHTML = `
    <div class="git-pop-head">
      <span>${files.length} cambios en ${escapeHtml(promptGit.textContent)}</span>
      <button type="button" class="blk-btn" style="opacity:1" id="gitDiffBtn">git diff</button>
    </div>
  `;
  if (files.length === 0) {
    gitPopover.innerHTML += '<div style="color:var(--text-muted);font-size:11.5px">Working tree clean</div>';
  } else {
    files.forEach((f) => {
      const row = document.createElement('div');
      row.className = 'git-file-row';
      row.innerHTML = `<span class="git-st">${escapeHtml(f.status)}</span><span>${escapeHtml(f.path)}</span>`;
      gitPopover.appendChild(row);
    });
  }
  gitPopover.classList.remove('hidden');
  document.getElementById('gitDiffBtn').onclick = () => {
    gitPopover.classList.add('hidden');
    executeCommand('git diff');
  };
};

document.addEventListener('click', (e) => {
  if (!e.target.closest('#gitPopover') && !e.target.closest('#promptGit')) {
    gitPopover.classList.add('hidden');
  }
});

document.getElementById('btnSnip').onclick = openSnipDialog;
document.getElementById('btnDocker').onclick = openDockerDialog;
document.getElementById('btnProcs').onclick = openProcDialog;
document.getElementById('btnSsh').onclick = openSshDialog;
document.getElementById('btnPorts').onclick = openPortsDialog;
document.getElementById('btnSettings').onclick = openSettingsDialog;

for (const tabBtn of document.querySelectorAll('.settings-tab-btn')) {
  tabBtn.onclick = () => {
    const target = tabBtn.dataset.stab;
    document.querySelectorAll('.settings-tab-btn').forEach((b) => b.classList.toggle('active', b === tabBtn));
    document.querySelectorAll('.settings-panel').forEach((p) => p.classList.toggle('hidden', p.dataset.spanel !== target));
  };
}

setTheme.addEventListener('change', () => {
  const preset = THEME_PRESETS[setTheme.value];
  if (preset) {
    setAccent.value = preset.accent_color;
    setTextPrimary.value = preset.text_primary;
    setTextSecondary.value = preset.text_secondary;
  }
  const next = readSettingsFromForm();
  populateSettingsForm(next);
  applySettings(next);
});

const liveSettingsInputs = [
  setAccent, setTextPrimary, setTextSecondary, setOpacity,
  setFontFamily, setTermSize, setUiSize, setLineHeight,
  setHighContrast, setReducedMotion, setStrongFocus, setSrAnnounce, setLanguageSelect,
];
for (const inp of liveSettingsInputs) {
  inp.addEventListener('input', () => {
    const next = readSettingsFromForm();
    populateSettingsForm(next);
    applySettings(next);
  });
}

setSaveBtn.onclick = async () => {
  const next = readSettingsFromForm();
  await invoke('save_settings', { settings: next });
  persistedSettings = next;
  settingsConfirmed = true;
  applySettings(next);
  settingsDialog.close();
  showToast(t('settings.saved'));
};

setResetBtn.onclick = async () => {
  const defaults = await invoke('reset_settings');
  persistedSettings = defaults;
  settingsConfirmed = true;
  populateSettingsForm(defaults);
  applySettings(defaults);
  showToast(t('settings.saved'));
};
dockerRefreshBtn.onclick = loadDockerContainers;
procRefreshBtn.onclick = loadProcesses;
portsRefreshBtn.onclick = async () => {
  const tab = activeTab();
  currentPorts = await invoke('list_ports', { tabId: tab?.sshMode ? tab.id : null });
  renderPortsTable();
};

snipSearch.addEventListener('input', renderSnipList);
dockerSearch.addEventListener('input', renderDockerList);
procSearch.addEventListener('input', renderProcTable);
sshSearch.addEventListener('input', renderSshList);
portsSearch.addEventListener('input', renderPortsTable);

cmdInput.addEventListener('input', renderHighlight);
cmdInput.addEventListener('keydown', (e) => {
  const tab = activeTab();
  if (!tab) return;
  if (e.key === 'Enter') {
    const val = cmdInput.value;
    cmdInput.value = '';
    acCandidates = [];
    acPopover.classList.add('hidden');
    renderHighlight();
    executeCommand(val);
  } else if (e.key === 'Tab') {
    e.preventDefault();
    const g = getGhost();
    if (acCandidates.length > 0) {
      applyCompletion(acCandidates[acIdx] || acCandidates[0]);
    } else if (g) {
      cmdInput.value += g;
      renderHighlight();
    }
  } else if (e.key === 'Escape') {
    acCandidates = [];
    acPopover.classList.add('hidden');
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    if (tab.history.length > 0) {
      tab.histIdx = tab.histIdx === -1 ? tab.history.length - 1 : Math.max(0, tab.histIdx - 1);
      cmdInput.value = tab.history[tab.histIdx];
      renderHighlight();
    }
  } else if (e.key === 'ArrowDown') {
    e.preventDefault();
    if (tab.histIdx !== -1) {
      if (tab.histIdx + 1 < tab.history.length) {
        tab.histIdx++;
        cmdInput.value = tab.history[tab.histIdx];
      } else {
        tab.histIdx = -1;
        cmdInput.value = '';
      }
      renderHighlight();
    }
  } else if (e.ctrlKey && e.key.toLowerCase() === 'c') {
    if (tab.runningBlockId !== null) {
      invoke('kill_block_command', { blockId: tab.runningBlockId });
    } else {
      cmdInput.value = '';
      renderHighlight();
    }
  }
});

const ptyObserver = new ResizeObserver(() => {
  const tab = activeTab();
  if (tab && tab.ptyActive && tab.fitAddon) {
    tab.fitAddon.fit();
    invoke('pty_resize', { tabId: tab.id, cols: tab.term.cols, rows: tab.term.rows });
  }
});
ptyObserver.observe(ptyHosts);

window.addEventListener('resize', () => {
  const tab = activeTab();
  if (tab && tab.ptyActive && tab.fitAddon) {
    tab.fitAddon.fit();
    invoke('pty_resize', { tabId: tab.id, cols: tab.term.cols, rows: tab.term.rows });
  }
});

window.addEventListener('keydown', (e) => {
  const mod = e.metaKey || e.ctrlKey;
  if (!mod) return;
  const k = e.key.toLowerCase();
  if (k === 't') {
    e.preventDefault();
    createTab(activeTab()?.cwd || homeDir);
  } else if (k === 'w') {
    e.preventDefault();
    closeTab(activeTabId);
  } else if (k === 'b') {
    e.preventDefault();
    fileSidebar.classList.toggle('hidden');
  } else if (k === 'g') {
    e.preventDefault();
    openSnipDialog();
  } else if (k === 'd') {
    e.preventDefault();
    openDockerDialog();
  } else if (k === 'm') {
    e.preventDefault();
    openProcDialog();
  } else if (k === 'h') {
    e.preventDefault();
    openSshDialog();
  } else if (k === 'p') {
    e.preventDefault();
    openPortsDialog();
  } else if (k === ',') {
    e.preventDefault();
    openSettingsDialog();
  }
});

async function boot() {
  try {
    await listen('block-output', ({ payload }) => {
      const tabId = blockOwner.get(payload.block_id);
      const tab = tabs.get(tabId);
      const b = tab?.blocks.get(payload.block_id);
      if (!b) return;
      b.outputEl.insertAdjacentHTML('beforeend', `${ansiToHtml(payload.line)}\n`);
      if (tab.id === activeTabId) blocksViewport.scrollTop = blocksViewport.scrollHeight;
    });

    await listen('block-done', ({ payload }) => {
      finishBlock(payload.block_id, payload.exit_code, payload.duration_ms);
      refreshStatusAndFiles();
    });

    await listen('pty-output', ({ payload }) => {
      const tab = tabs.get(payload.tab_id);
      if (tab?.term) tab.term.write(payload.data);
    });

    await listen('pty-exit', ({ payload }) => {
      const tab = tabs.get(payload.tab_id);
      if (!tab) return;
      const label = tab.ptyLabel;
      tab.ptyActive = false;
      tab.activeCmd = '';
      tab.ptyLabel = '';
      // If we are in sshMode and an interactive remote command (like agy/vim) exited, stay in sshMode!
      // If the master SSH auth PTY exited before ControlMaster, ssh_tabs was cleaned in backend.
      invoke('ssh_check_ready', { tabId: tab.id }).then((stillSsh) => {
        if (!stillSsh) {
          tab.sshMode = false;
          tab.sshAlias = '';
        }
        const id = createBlock(tab, label, false);
        finishBlock(id, payload.exit_code, 0, `[sesión TTY finalizada — exit ${payload.exit_code}]`);
        if (tab.id === activeTabId) switchTab(tab.id);
        else renderTabs();
      });
    });

    const loadedSettings = await invoke('get_settings');
    persistedSettings = loadedSettings;
    applySettings(loadedSettings);
    homeDir = await invoke('get_initial_cwd');
    createTab(homeDir);
    setInterval(refreshStatusAndFiles, 4000);
    setInterval(() => {
      const tab = activeTab();
      if (tab?.kind === 'doc') renderDocTab(tab, false);
      if (tab?.runningBlockId !== null) {
        const b = tab.blocks.get(tab.runningBlockId);
        if (b && b.startedAt) {
          const elapsed = Date.now() - b.startedAt;
          if (elapsed > 500) {
            b.badgeEl.textContent = `${(elapsed / 1000).toFixed(1)}s…`;
          }
        }
      }
    }, 200);
  } catch (err) {
    showToast(`Error init: ${err}`);
  }
}

boot();
