import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  AlertCircle, AlertTriangle, Check, ChevronDown, ChevronRight, CircleCheck,
  Layers, Plus, Search, ShieldCheck, SlidersHorizontal, Trash2, X,
} from "lucide-react";
import { api, type ContextModel, type ContextSeries, type SettingsPatch } from "../lib/api";
import {
  CONTEXT_WINDOW_MAX_TOKENS as MAX, CONTEXT_WINDOW_MIN_TOKENS as MIN,
  CONTEXT_WINDOW_WARN_THRESHOLD as WARN, PRESET_OPTIONS, PRESET_TOKEN_SET,
  formatContextLengthLabel, parseCustomContextInput, resolveDraftFromSaved,
  type ContextInputUnit,
} from "../lib/context-length";
import { ModelFamilyIcon } from "./ModelIcons";
import "./context-overrides.css";

const groups = {
  codex: { title: "Codex 系列", hint: "GPT · Codex 模型", icon: "GPT" },
  claude: { title: "Claude 系列", hint: "Opus · Sonnet · Haiku 等", icon: "Claude" },
  other: { title: "其他模型", hint: "Gemini · DeepSeek · GLM 等", icon: "其他" },
};
const keys = Object.keys(groups) as ContextSeries[];
const label = (tokens: number) => formatContextLengthLabel("custom", tokens);

export function CompactFloorHint({ tokens }: { tokens?: number | null }) {
  if (tokens == null || tokens < MIN || tokens >= 100_000) return null;
  return <p className="mt-1 text-[11.5px] text-[var(--text-secondary)]">
    模型目录 {label(tokens)}；Claude 自动压缩窗口（autoCompactWindow）最低为 100K。
  </p>;
}

type Props = {
  series: NonNullable<SettingsPatch["seriesOverrides"]>;
  models: Record<string, number>;
  globalWindow?: number | null;
  disabled: boolean;
  globalWarning: boolean;
  save: (patch: SettingsPatch, note: string) => Promise<boolean>;
};
type Editor = { anchor: HTMLButtonElement; id?: string };

function useDraft(initial: number, max = MAX) {
  const [draft, setDraft] = useState(() => resolveDraftFromSaved(initial));
  const parsed = parseCustomContextInput(draft.raw, draft.unit);
  const above = parsed.tokens != null && parsed.tokens > max && max < MAX;
  const error = above ? `超出该模型支持上限：最高 ${label(max)}，请调低后重试。` : parsed.error;
  const fix = Math.min(parsed.fixTo ?? max, max);
  function switchUnit(unit: ContextInputUnit) {
    const tokens = parsed.tokens;
    if (tokens == null || !Number.isFinite(tokens)) setDraft({ ...draft, unit });
    else setDraft({ unit, raw: String(unit === "k" ? Math.round(tokens / 1000) : tokens) });
  }
  return { ...draft, setDraft, switchUnit, tokens: parsed.tokens, error, fix };
}

function CustomInput({ draft, disabled, apply, actions }: {
  draft: ReturnType<typeof useDraft>;
  disabled: boolean;
  apply: () => void;
  actions?: React.ReactNode;
}) {
  const { unit, raw, tokens, error, fix } = draft;
  return <>
    <div className="ctx-custom-row">
      {actions && <span className="ctx-custom-label">自定义数值</span>}
      <div className={`ctx-input-group ${error ? "has-error" : ""}`}>
        <input autoFocus inputMode="numeric" className="ctx-input" aria-label="自定义数值"
          aria-invalid={!!error} value={raw} disabled={disabled}
          onChange={event => draft.setDraft({ raw: event.target.value, unit })}
          onKeyDown={event => { if (event.key === "Enter" && !error) apply(); }} />
        <div className="unit-switch">
          {(["k", "tokens"] as const).map(value => <button key={value} type="button"
            className="unit-btn" disabled={disabled} data-active={value === unit}
            aria-pressed={value === unit} onClick={() => draft.switchUnit(value)}>
            {value === "k" ? "K" : value}
          </button>)}
        </div>
      </div>
      {tokens != null && Number.isFinite(tokens) && <span className="ctx-conv">
        {unit === "k" ? `= ${tokens.toLocaleString("en-US")} tokens` : `≈ ${tokens / 1000}K`}
      </span>}
      {actions && <><span className="ctx-range-hint">支持 32K – 1M</span>{actions}</>}
    </div>
    {error && <div role="alert" className="ctx-error-row">
      <span className="ctx-error-msg"><AlertCircle size={13} />{error}</span>
      <button type="button" className="ctx-quick-fix" disabled={disabled}
        onClick={() => draft.setDraft(resolveDraftFromSaved(fix))}>设为 {label(fix)}</button>
    </div>}
  </>;
}

function Presets({ name, value, custom, max = MAX, disabled, series, onChange }: {
  name: string;
  value?: number;
  custom: boolean;
  max?: number;
  disabled: boolean;
  series?: boolean;
  onChange: (value: number | "custom" | undefined) => void;
}) {
  return <div role="radiogroup" aria-label={`${name}上下文上限`}
    className={`seg-control ${series ? "seg-row" : "seg-pop"}`}>
    {PRESET_OPTIONS.map(option => {
      if (option.id === "auto" && !series) return null;
      const isCustom = option.id === "custom";
      const active = isCustom ? custom : !custom && value === option.tokens;
      const exceeds = (option.tokens ?? 0) > max;
      return <button type="button" key={option.id} className="seg-btn" role="radio"
        aria-checked={active} data-active={active} data-high={active && (value ?? 0) > WARN}
        disabled={disabled || exceeds} title={exceeds ? `该模型最高 ${label(max)}` : undefined}
        onClick={() => onChange(isCustom ? "custom" : option.tokens)}>
        {option.id === "auto" ? "跟随全局" : option.label}
        {series && isCustom && active && value != null && <b className="seg-val">{label(value)}</b>}
      </button>;
    })}
  </div>;
}

function SeriesRow({ group, value, disabled, clamped, save }: {
  group: ContextSeries;
  value?: number;
  disabled: boolean;
  clamped: ContextModel[];
  save: (tokens?: number) => Promise<boolean>;
}) {
  const { title, icon, hint } = groups[group];
  const [editing, setEditing] = useState(false);
  const draft = useDraft(value ?? 300_000);
  const custom = editing || (value != null && !PRESET_TOKEN_SET.has(value));
  const apply = async (tokens?: number) => {
    if (await save(tokens)) setEditing(false);
  };
  const applyDraft = () => {
    if (!draft.error && draft.tokens != null) void apply(draft.tokens);
  };
  return <div className="series-item" data-editing={editing}>
    <div className="series-row">
      <div className="series-meta">
        {group === "other" ? <span className="other-icon"><Layers size={16} /></span> : <ModelFamilyIcon family={icon} />}
        <div className="series-text"><span className="series-name">{title}</span>
          <span className="series-sub">{hint}
            {!editing && clamped.length > 0 && <span className="clamp-note">
              <span className="sub-sep">·</span><ShieldCheck size={11} />
              {clamped.length === 1 ? `${clamped[0].displayName} 自动适配 ${label(clamped[0].maxWindow)}` : `${clamped.length} 个模型按上限适配`}
            </span>}
          </span>
        </div>
      </div>
      <Presets series name={title} value={editing ? undefined : value} custom={custom} disabled={disabled}
        onChange={next => {
          if (next !== "custom") return void apply(next);
          draft.setDraft(resolveDraftFromSaved(value));
          setEditing(true);
        }} />
    </div>
    {editing && <div className="series-drawer">
      <CustomInput draft={draft} disabled={disabled} apply={applyDraft} actions={
        <div className="drawer-actions">
          <button type="button" className="btn-ghost" disabled={disabled} onClick={() => setEditing(false)}>取消</button>
          <button type="button" className="btn-apply sm" disabled={disabled || !!draft.error} onClick={applyDraft}>应用</button>
        </div>
      } />
    </div>}
    <CompactFloorHint tokens={editing ? draft.tokens : value} />
  </div>;
}

function ModelLimit({ model, saved, series, globalWindow, disabled, onSave, footer }: {
  footer: (confirm: React.ReactNode) => React.ReactNode;
  model: ContextModel;
  saved?: number;
  series: Props["series"];
  globalWindow: Props["globalWindow"];
  disabled: boolean;
  onSave: (tokens: number) => void;
}) {
  const groupValue = series[model.series];
  const inherited = Math.min(groupValue ?? globalWindow ?? model.defaultWindow, model.maxWindow);
  const initial = saved ?? inherited;
  const [preset, setPreset] = useState<number | null>(
    PRESET_TOKEN_SET.has(initial) && initial <= model.maxWindow ? initial : null,
  );
  const draft = useDraft(initial, model.maxWindow);
  const tokens = preset ?? (draft.error ? null : draft.tokens);
  const submit = () => {
    if (tokens != null && !disabled && tokens <= model.maxWindow) onSave(tokens);
  };
  return <>
    <div className="pop-section">
      <div className="pop-label-row"><span className="pop-label">上下文上限</span>
        <span className="pop-label-hint">该模型最高 {label(model.maxWindow)}</span>
      </div>
      <Presets name="单模型" value={tokens ?? undefined} max={model.maxWindow} disabled={disabled}
        custom={preset == null} onChange={next => {
          if (typeof next === "number") setPreset(next);
          else {
            if (preset != null) draft.setDraft(resolveDraftFromSaved(preset));
            setPreset(null);
          }
        }} />
      {preset == null && <CustomInput draft={draft} disabled={disabled} apply={submit} />}
      {tokens != null && <div className="pop-preview ok" aria-live="polite">
        <CircleCheck size={13} />
        <span>模型目录 <b>{label(tokens)}</b>，优先于{groupValue ? ` ${groups[model.series].title}` : "全局默认"} {label(inherited)}</span>
        {tokens > WARN && <span className="hi-tag">高消耗</span>}
      </div>}
      <CompactFloorHint tokens={tokens} />
    </div>
    {footer(<button type="button" className="btn-apply sm" disabled={disabled || tokens == null} onClick={submit}>
      {saved == null ? "添加覆盖" : "保存修改"}
    </button>)}
  </>;
}

function ModelEditor({ editor, catalog, models, disabled, series, globalWindow, close, update }: {
  editor: Editor;
  catalog: ContextModel[];
  close: () => void;
  update: (id: string, tokens?: number) => Promise<boolean>;
} & Pick<Props, "models" | "series" | "globalWindow" | "disabled">) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [failed, setFailed] = useState(false);
  const persist = async (id: string, tokens?: number) => {
    setFailed(false);
    if (!await update(id, tokens)) setFailed(true);
  };
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(editor.id);
  const model = catalog.find(item => item.id === selected);
  const matches = catalog.filter(item => `${item.id} ${item.displayName}`.toLowerCase().includes(query.toLowerCase().trim()));
  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    const position = () => {
      const anchor = editor.anchor.getBoundingClientRect();
      const left = editor.id ? anchor.right - element.offsetWidth : anchor.left;
      const below = anchor.bottom + 6;
      const top = below + element.offsetHeight < window.innerHeight - 12 ? below : anchor.top - element.offsetHeight - 6;
      element.style.left = `${Math.max(12, Math.min(left, window.innerWidth - element.offsetWidth - 12))}px`;
      element.style.top = `${Math.max(12, Math.min(top, window.innerHeight - element.offsetHeight - 12))}px`;
    };
    position();
    const observer = new ResizeObserver(position);
    observer.observe(element);
    window.addEventListener("resize", position);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", position);
      element.close();
      editor.anchor.focus({ preventScroll: true });
    };
  }, [editor]);
  const footer = (confirm: React.ReactNode) => <div className="pop-foot">
    {editor.id ? <button type="button" className="btn-text-danger" disabled={disabled}
      onClick={() => void persist(editor.id!)}><Trash2 size={13} />移除覆盖</button>
      : <span className="pop-foot-hint"><kbd>Esc</kbd>关闭</span>}
    <button type="button" className="btn-ghost" disabled={disabled} onClick={close}>取消</button>
    {confirm}
  </div>;
  return <dialog ref={dialog} className="pop" aria-label="单模型上下文上限"
    onCancel={event => { event.preventDefault(); if (!disabled) close(); }}
    onPointerDown={event => {
      if (event.target !== dialog.current || disabled) return;
      const bounds = event.currentTarget.getBoundingClientRect();
      if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) close();
    }}>
    {editor.id ? <div className="pop-head">
      <ModelFamilyIcon family={model?.family ?? ""} size="sm" /><span className="pop-head-id">{editor.id}</span>
    </div> : <>
      <div className="pop-search">
        <Search size={14} />
        <input className="pop-search-input" autoFocus value={query} placeholder="搜索模型名称…" aria-label="搜索模型"
          disabled={disabled} onChange={event => { setQuery(event.target.value); setSelected(undefined); }}
          onKeyDown={event => {
            if (event.key === "Enter" && !event.nativeEvent.isComposing) {
              setSelected(matches.find(item => !Object.hasOwn(models, item.id) && item.maxWindow >= MIN)?.id);
            }
          }} />
        {query && <button type="button" className="pop-clear" aria-label="清空搜索" onClick={() => setQuery("")}><X size={13} /></button>}
      </div>
      <div className="pop-list">
        {!matches.length && <div className="pop-empty">没有匹配的模型</div>}
        {keys.map(key => {
          const rows = matches.filter(item => item.series === key);
          return rows.length > 0 && <div key={key}>
            <div className="pop-group">{groups[key].title}</div>
            {rows.map(item => {
              const exists = Object.hasOwn(models, item.id);
              return <button type="button" className="pop-item" key={item.id} data-selected={selected === item.id}
                aria-pressed={selected === item.id} disabled={exists || item.maxWindow < MIN || disabled}
                onClick={() => setSelected(item.id)}>
                <ModelFamilyIcon family={item.family} size="sm" />
                <span className="pi-id">{item.id}</span>
                {exists && <span className="pi-tag">已覆盖</span>}
                <span className="pi-max">最高 {label(item.maxWindow)}</span>
                {selected === item.id && <Check size={13} className="pi-check" />}
              </button>;
            })}
          </div>;
        })}
      </div>
    </>}
    {failed && <div className="ctx-error-row px-3 py-2" role="alert">未能保存，请重试或重新加载模型目录。</div>}
    {model ? <ModelLimit key={model.id} model={model} saved={models[model.id]} series={series}
      globalWindow={globalWindow} disabled={disabled} footer={footer} onSave={tokens => void persist(model.id, tokens)} />
      : footer(<button type="button" className="btn-apply sm" disabled>添加覆盖</button>)}
  </dialog>;
}

export function ContextOverrides({ series, models, globalWindow, globalWarning, disabled, save }: Props) {
  const [expanded, setExpanded] = useState(false);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [catalog, setCatalog] = useState<ContextModel[]>([]);
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    if (!expanded) return;
    let active = true;
    setStatus("loading");
    setCatalog([]);
    api.listContextModels().then(rows => {
      if (!active) return;
      setCatalog(rows);
      setStatus(rows.length ? "ready" : "error");
    }).catch(() => { if (active) setStatus("error"); });
    return () => { active = false; };
  }, [expanded, retry]);

  const byId = new Map(catalog.map(model => [model.id, model]));
  const entries = Object.entries(models);
  const configured = keys.filter(key => series[key] != null);
  const summary = [configured.length && `${configured.length} 个系列`, entries.length && `${entries.length} 个模型`]
    .filter(Boolean).join("、");
  const high = [
    ...configured.filter(key => series[key]! > WARN).map(key => `${groups[key].title} ${label(series[key]!)}`),
    ...entries.filter(([id, value]) => Math.min(value, byId.get(id)?.maxWindow ?? MAX) > WARN)
      .map(([id, value]) => `${id} ${label(value)}`),
  ];
  const update = async (id: string, tokens?: number) => {
    const next = { ...models };
    if (tokens == null) delete next[id];
    else next[id] = tokens;
    const saved = await save({ modelOverrides: next }, tokens == null ? "已移除模型覆盖" : "已更新模型覆盖");
    if (saved) setEditor(null);
    return saved;
  };
  return <div className="context-limits">
    <div className="ovr" data-open={expanded}>
      <button type="button" className="ovr-toggle" aria-expanded={expanded} aria-controls="context-overrides"
        onClick={() => setExpanded(!expanded)}>
        <SlidersHorizontal size={14} className="ovr-toggle-icon" />
        <span className="ovr-toggle-title">按模型单独配置</span>
        <span className="ovr-toggle-sep">·</span>
        <span className="ovr-toggle-status">{summary ? `已覆盖 ${summary}` : "未覆盖"}</span>
        {!expanded && entries.some(([, value]) => value > WARN) && (
          <span className="hi-tag" data-testid="ctx-model-high">单模型高消耗</span>
        )}
        {!expanded && configured.map(key => <span key={key} className="ovr-chip" data-high={series[key]! > WARN}>
          {groups[key].title.replace(" 系列", "")} <b className="v">{label(series[key]!)}</b>
        </span>)}
        <ChevronDown className="ovr-chevron" size={15} />
      </button>
      {expanded && <div className="ovr-body" id="context-overrides">
        <div className="ovr-legend">
          <span className="ovr-legend-label">生效优先级</span>
          {["单模型覆盖", "系列设定", "全局默认"].map((text, index) =>
            <span className="priority" key={text}><span className="lg-chip"><i>{index + 1}</i>{text}</span><ChevronRight size={12} /></span>)}
          <span className="lg-chip guard"><ShieldCheck size={12} />按模型与平台支持上限自动适配</span>
        </div>
        <div className="ovr-group">
          <div className="ovr-group-head"><span className="ovr-group-title">按系列批量设置</span>
            <span className="ovr-group-hint">选「跟随全局」即恢复默认</span></div>
          <div className="series-list">
            {keys.map(key => <SeriesRow key={key} group={key} value={series[key]} disabled={disabled}
              clamped={catalog.filter(model => model.series === key && !Object.hasOwn(models, model.id) && (series[key] ?? 0) > model.maxWindow)}
              save={tokens => {
                const next = { ...series };
                if (tokens == null) delete next[key];
                else next[key] = tokens;
                return save({ seriesOverrides: next }, `已更新${groups[key].title}上下文长度`);
              }} />)}
          </div>
        </div>
        {!globalWarning && high.length > 0 && <div className="ctx-warn-strip ovr-warn" role="status">
          <AlertTriangle size={14} /><span><strong>高消耗提醒：</strong>
          {high.length > 3 ? `${high.length} 项设置` : high.join("、")} 超过 400K，将显著增加 Token 消耗与响应耗时，部分模型存在阶梯计费。</span>
        </div>}
        <div className="ovr-group">
          <div className="ovr-group-head"><span className="ovr-group-title">单模型覆盖</span>
            <span className="ovr-group-hint">{entries.length ? "移除后恢复按所属系列生效" : "优先于系列设定和全局默认"}</span></div>
          <div className="model-list">
            {entries.map(([id, value]) => {
              const model = byId.get(id);
              const inherited = model && series[model.series];
              return <div className="model-row" key={id} data-editing={editor?.id === id}>
                <div className="model-meta">
                  <ModelFamilyIcon family={model?.family ?? ""} size="sm" />
                  <span className="model-id">{id}</span>
                  {value < 100_000 ? <CompactFloorHint tokens={value} /> :
                    <span className="model-note">{model ? `优先于${groups[model.series].title}设定（${inherited ? label(inherited) : "跟随全局"}）` : status === "ready" ? "当前目录不可用" : ""}</span>}
                </div>
                <div className="model-actions">
                  {model && value > model.maxWindow && <span className="model-eff">实际 {label(model.maxWindow)}</span>}
                  <button className="val-btn" type="button" aria-label={`编辑 ${id}`} data-high={value > WARN}
                    disabled={disabled || !model || model.maxWindow < MIN} aria-expanded={editor?.id === id} aria-haspopup="dialog"
                    onClick={event => setEditor({ anchor: event.currentTarget, id })}>
                    <span className="val-dot" />{label(value)}<ChevronDown size={12} />
                  </button>
                  <button className="del-btn" type="button" aria-label={`移除 ${id}`} disabled={disabled}
                    onClick={() => void update(id)}><X size={14} /></button>
                </div>
              </div>;
            })}
          </div>
          <div className="add-row">
            <button type="button" className="add-btn" aria-haspopup="dialog" aria-expanded={!!editor && !editor.id}
              disabled={disabled || status !== "ready"} onClick={event => setEditor({ anchor: event.currentTarget })}>
              <Plus size={13} />添加模型覆盖
            </button>
            {status === "loading" && <span className="ovr-group-hint">正在加载模型…</span>}
            {status === "error" && <button type="button" className="btn-ghost" onClick={() => setRetry(value => value + 1)}>目录不可用，重试</button>}
          </div>
        </div>
      </div>}
    </div>
    {editor && <ModelEditor editor={editor} catalog={catalog} models={models} series={series} globalWindow={globalWindow}
      disabled={disabled} close={() => setEditor(null)} update={update} />}
  </div>;
}
