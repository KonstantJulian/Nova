import { useEffect, useMemo, useRef, useState, type CSSProperties, type ChangeEvent, type ReactNode, type PointerEvent as ReactPointerEvent } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openNativeDialog } from "@tauri-apps/plugin-dialog";
import {
  ArrowRight, Blocks, Check, ChevronDown, Layers,
  Cpu, FolderOpen, Gamepad2, HardDrive, Home, ImagePlus, Library, Pencil,
  LoaderCircle, Minus, Monitor, Palette, Play, Plus, RefreshCw, Search,
  Settings, ShieldCheck, Sparkles, Square, X, Zap, FileText, Copy,
  CloudDownload, ExternalLink, PackageCheck, SlidersHorizontal,
} from "lucide-react";
import "./App.css";

type PrismInstance = { id: string; name: string };
type CatalogType = "mod" | "shader" | "resourcepack" | "datapack" | "modpack" | "world";
type CatalogHit = { project_id: string; slug: string; title: string; description: string; author: string; downloads: number; icon_url: string };
type CatalogSource = "modrinth" | "curseforge";
type WorldEntry = { name: string };
type InstalledCategory = "mod" | "shader" | "resourcepack" | "datapack" | "world";
type InstalledContent = { category: InstalledCategory; filename: string; display_name: string; enabled: boolean; size_bytes: number; world_name: string | null };
type Page = "Home" | "Library" | "Profile" | "Mods" | "Logs" | "Settings";
type LoaderKind = "vanilla" | "fabric" | "forge" | "neoforge" | "quilt";
type PickerOption = { value: string; label: string; meta?: string };
type BackgroundPreset = "aurora" | "violet" | "ocean" | "ember" | "midnight";

const NAV: { label: Page; icon: typeof Home }[] = [
  { label: "Home", icon: Home },
  { label: "Library", icon: Library },
  { label: "Mods", icon: Blocks },
  { label: "Logs", icon: FileText },
  { label: "Settings", icon: Settings },
];

const BACKGROUNDS: { id: BackgroundPreset; name: string; preview: string; css: string }[] = [
  { id: "aurora", name: "Aurora", preview: "linear-gradient(135deg,#102b3c,#34245d 55%,#111421)", css: "radial-gradient(ellipse at 75% 15%,rgba(73,132,165,.35),transparent 38%),radial-gradient(ellipse at 15% 90%,rgba(129,91,210,.25),transparent 42%),#090b14" },
  { id: "violet", name: "Violet haze", preview: "linear-gradient(135deg,#25184d,#563c8f,#101321)", css: "radial-gradient(ellipse at 82% 18%,rgba(142,105,255,.34),transparent 38%),radial-gradient(ellipse at 12% 100%,rgba(95,65,167,.30),transparent 42%),#090a13" },
  { id: "ocean", name: "Deep ocean", preview: "linear-gradient(135deg,#0d3644,#1c3e69,#101522)", css: "radial-gradient(ellipse at 82% 15%,rgba(45,151,175,.30),transparent 40%),radial-gradient(ellipse at 12% 90%,rgba(48,94,171,.25),transparent 42%),#080d15" },
  { id: "ember", name: "Ember", preview: "linear-gradient(135deg,#3b2633,#77503b,#111421)", css: "radial-gradient(ellipse at 82% 15%,rgba(195,119,78,.28),transparent 40%),radial-gradient(ellipse at 14% 95%,rgba(119,74,130,.26),transparent 42%),#0e0b12" },
  { id: "midnight", name: "Midnight", preview: "linear-gradient(135deg,#171b2b,#292d42,#080a12)", css: "radial-gradient(ellipse at 72% 0%,rgba(118,129,170,.20),transparent 40%),#080a12" },
];

function readStoredPreset(): BackgroundPreset {
  const saved = localStorage.getItem("nova.background.preset");
  return BACKGROUNDS.some((item) => item.id === saved) ? (saved as BackgroundPreset) : "aurora";
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function App() {
  const [page, setPage] = useState<Page>("Home");
  const [instances, setInstances] = useState<PrismInstance[]>([]);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [launching, setLaunching] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [notice, setNotice] = useState("Connecting to Prism…");
  const [showCreate, setShowCreate] = useState(false);
  const [profileName, setProfileName] = useState("My Minecraft profile");
  const [minecraftVersion, setMinecraftVersion] = useState("");
  const [minecraftVersions, setMinecraftVersions] = useState<string[]>([]);
  const [versionsLoading, setVersionsLoading] = useState(false);
  const [loader, setLoader] = useState<LoaderKind>("vanilla");
  const [loaderVersions, setLoaderVersions] = useState<string[]>([]);
  const [loaderVersion, setLoaderVersion] = useState("");
  const [loaderVersionsLoading, setLoaderVersionsLoading] = useState(false);
  const [creating, setCreating] = useState(false);
  const [logMode, setLogMode] = useState<"nova" | "minecraft">("nova");
  const [logInstance, setLogInstance] = useState("");
  const [logText, setLogText] = useState("");
  const [logsLoading, setLogsLoading] = useState(false);
  const [selectedInstance, setSelectedInstance] = useState("");
  const [installedContent, setInstalledContent] = useState<InstalledContent[]>([]);
  const [installedCategory, setInstalledCategory] = useState<InstalledCategory>("mod");
  const [modsLoading, setModsLoading] = useState(false);
  const [modSearch, setModSearch] = useState("");
  const [modBusy, setModBusy] = useState<string | null>(null);
  const [modTab, setModTab] = useState<"installed" | "discover">("installed");
  const [catalogType, setCatalogType] = useState<CatalogType>("mod");
  const [catalogSource, setCatalogSource] = useState<CatalogSource>("modrinth");
  const [curseForgeKeyConfigured, setCurseForgeKeyConfigured] = useState(false);
  const [curseForgeKeyChecking, setCurseForgeKeyChecking] = useState(false);
  const [curseForgeStatusLoaded, setCurseForgeStatusLoaded] = useState(false);
  const [curseForgeKeyInput, setCurseForgeKeyInput] = useState("");
  const [curseForgeKeySaving, setCurseForgeKeySaving] = useState(false);
  const [profileNameDraft, setProfileNameDraft] = useState("");
  const [profileRenameBusy, setProfileRenameBusy] = useState(false);
  const lastModsInstance = useRef("");
  const [catalogQuery, setCatalogQuery] = useState("");
  const [catalogResults, setCatalogResults] = useState<CatalogHit[]>([]);
  const [catalogLoading, setCatalogLoading] = useState(false);
  const [installingProject, setInstallingProject] = useState<string | null>(null);
  const [worlds, setWorlds] = useState<WorldEntry[]>([]);
  const [selectedWorld, setSelectedWorld] = useState("");
  const [worldImporting, setWorldImporting] = useState(false);
  const [backgroundPreset, setBackgroundPreset] = useState<BackgroundPreset>(readStoredPreset);
  const [customBackground, setCustomBackground] = useState(() => localStorage.getItem("nova.background.custom") || "");
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const desktop = isTauri();

  const refreshInstances = async () => {
    if (!isTauri()) {
      setLoading(false);
      setNotice("Preview mode · open NOVA as a desktop app to connect Prism.");
      return;
    }
    setRefreshing(true);
    try {
      const found = await invoke<PrismInstance[]>("get_prism_instances");
      setInstances(found);
      setSelectedInstance((current) => found.some((item) => item.id === current) ? current : (found[0]?.id ?? ""));
      setNotice(`Connected · ${found.length} Prism ${found.length === 1 ? "profile" : "profiles"} found`);
    } catch (error) {
      setNotice(`Prism connection issue: ${String(error)}`);
    } finally {
      setLoading(false);
      setRefreshing(false);
    }
  };

  useEffect(() => { void refreshInstances(); }, []);
  useEffect(() => {
    if (desktop && notice) void invoke("write_nova_log", { level: notice.toLowerCase().includes("could not") || notice.toLowerCase().includes("error") ? "ERROR" : "INFO", message: notice }).catch(() => {});
  }, [notice, desktop]);

  const filteredInstances = useMemo(() => {
    const query = search.trim().toLowerCase();
    if (!query) return instances;
    return instances.filter((item) => item.name.toLowerCase().includes(query) || item.id.toLowerCase().includes(query));
  }, [instances, search]);

  const loadMods = async (instanceId: string) => {
    if (!instanceId || !isTauri()) { setInstalledContent([]); return; }
    setModsLoading(true);
    try {
      const found = await invoke<InstalledContent[]>("get_installed_content", { instanceId });
      setInstalledContent(found);
      setNotice(`${found.length} installed content items in ${instances.find((item) => item.id === instanceId)?.name ?? instanceId}`);
    } catch (error) {
      setInstalledContent([]);
      setNotice(`Could not read installed content: ${String(error)}`);
    } finally {
      setModsLoading(false);
    }
  };

  useEffect(() => {
    if (page === "Mods" && selectedInstance) {
      void loadMods(selectedInstance);
      if (lastModsInstance.current !== selectedInstance) {
        lastModsInstance.current = selectedInstance;
        setCatalogResults([]);
        setCatalogQuery("");
        setCatalogType("mod");
        setCatalogSource("modrinth");
        setModTab("installed");
      }
      void refreshWorlds(selectedInstance);
    }
  }, [page, selectedInstance]);

  const openProfile = (instance: PrismInstance) => {
    setSelectedInstance(instance.id);
    setProfileNameDraft(instance.name);
    setPage("Profile");
  };

  const openProfileContent = (type: CatalogType, tab: "installed" | "discover" = "discover") => {
    if (!selectedInstance) return;
    lastModsInstance.current = selectedInstance;
    setCatalogType(type);
    setCatalogSource(type === "world" ? "curseforge" : "modrinth");
    setCatalogResults([]);
    setCatalogQuery("");
    setModTab(tab);
    if (type === "datapack" || type === "world") void refreshWorlds(selectedInstance);
    setPage("Mods");
  };

  const renameProfile = async () => {
    if (!selectedInstance || !profileNameDraft.trim() || !desktop) return;
    setProfileRenameBusy(true);
    try {
      const message = await invoke<string>("rename_prism_instance", { instanceId: selectedInstance, name: profileNameDraft.trim() });
      setNotice(message);
      await refreshInstances();
    } catch (error) { setNotice(`Could not rename profile: ${String(error)}`); }
    finally { setProfileRenameBusy(false); }
  };

  const openProfileFolder = async () => {
    if (!selectedInstance) return;
    try { await invoke("open_prism_instance_folder", { instanceId: selectedInstance }); }
    catch (error) { setNotice(`Could not open profile folder: ${String(error)}`); }
  };

  const loadCurseForgeStatus = async () => {
    if (!desktop) { setCurseForgeStatusLoaded(true); return false; }
    setCurseForgeKeyChecking(true);
    try {
      const configured = await invoke<boolean>("get_curseforge_api_key_status");
      setCurseForgeKeyConfigured(configured);
      setCurseForgeStatusLoaded(true);
      return configured;
    } catch (error) {
      setCurseForgeKeyConfigured(false);
      setCurseForgeStatusLoaded(true);
      setNotice(`Could not check CurseForge connection: ${String(error)}`);
      return false;
    } finally { setCurseForgeKeyChecking(false); }
  };

  const chooseCatalogSource = async (source: CatalogSource) => {
    setCatalogSource(source);
    setCatalogResults([]);
    setCatalogQuery("");
    setModTab("discover");
    if (source === "modrinth") {
      setNotice("Modrinth selected. Search the public catalogue without an API key.");
      return;
    }
    const configured = await loadCurseForgeStatus();
    setNotice(configured
      ? "CurseForge selected. Search compatible Minecraft projects."
      : "CurseForge selected. Add your approved API key in Settings to search and download.");
  };

  const saveCurseForgeKey = async () => {
    if (!desktop || !curseForgeKeyInput.trim()) return;
    setCurseForgeKeySaving(true);
    try {
      const message = await invoke<string>("save_curseforge_api_key", { apiKey: curseForgeKeyInput.trim() });
      setCurseForgeKeyInput("");
      setCurseForgeKeyConfigured(true);
      setNotice(message);
    } catch (error) { setNotice(`Could not save CurseForge key: ${String(error)}`); }
    finally { setCurseForgeKeySaving(false); }
  };

  useEffect(() => { if (desktop) void loadCurseForgeStatus(); }, [desktop]);
  useEffect(() => { if (page === "Settings") void loadCurseForgeStatus(); }, [page, desktop]);

  const launchInstance = async (instance: PrismInstance) => {
    if (!desktop) { setNotice("Launch Minecraft from the NOVA desktop app."); return; }
    setLaunching(instance.id);
    setNotice(`Starting ${instance.name} through Prism…`);
    try {
      await invoke("launch_prism_instance", { id: instance.id });
      setNotice(`${instance.name} was handed over to Prism Launcher.`);
    } catch (error) {
      setNotice(`Could not start ${instance.name}: ${String(error)}`);
    } finally { setLaunching(null); }
  };

  const loadMinecraftVersions = async () => {
    if (!isTauri()) return;
    setVersionsLoading(true);
    try {
      const found = await invoke<string[]>("get_minecraft_versions");
      setMinecraftVersions(found);
      setMinecraftVersion((current) => current && found.includes(current) ? current : (found[0] ?? ""));
    } catch (error) {
      setNotice(`Could not load Minecraft versions: ${String(error)}`);
    } finally { setVersionsLoading(false); }
  };

  const loadLoaderVersions = async (kind: LoaderKind, version: string) => {
    if (kind === "vanilla" || !version || !isTauri()) { setLoaderVersions([]); setLoaderVersion(""); return; }
    setLoaderVersionsLoading(true);
    setLoaderVersions([]);
    setLoaderVersion("");
    try {
      const found = await invoke<string[]>("get_loader_versions", { loader: kind, minecraftVersion: version });
      setLoaderVersions(found);
      setLoaderVersion(found[0] ?? "");
      if (!found.length) setNotice(`No ${kind} versions were found for Minecraft ${version}.`);
    } catch (error) {
      setNotice(`Could not load ${kind} versions: ${String(error)}`);
    } finally { setLoaderVersionsLoading(false); }
  };

  const openCreateModal = () => {
    setShowCreate(true);
    if (!minecraftVersions.length) void loadMinecraftVersions();
  };

  const createProfile = async () => {
    if (!profileName.trim() || !minecraftVersion || (loader !== "vanilla" && !loaderVersion)) return;
    setCreating(true);
    setNotice("Creating profile inside your Prism library…");
    try {
      const result = await invoke<string>("create_prism_profile", {
        name: profileName.trim(),
        minecraftVersion,
        loader,
        loaderVersion,
      });
      setShowCreate(false);
      setNotice(result);
      await refreshInstances();
      setPage("Library");
    } catch (error) {
      setNotice(`Could not create profile: ${String(error)}`);
    } finally { setCreating(false); }
  };

  const toggleInstalledContent = async (item: InstalledContent) => {
    if (!selectedInstance || item.category === "world") return;
    setModBusy(item.filename);
    try {
      await invoke("toggle_installed_content", {
        instanceId: selectedInstance, category: item.category, filename: item.filename,
        enabled: !item.enabled, worldName: item.world_name,
      });
      await loadMods(selectedInstance);
    } catch (error) { setNotice(`Could not update ${item.display_name}: ${String(error)}`); }
    finally { setModBusy(null); }
  };

  const openModsFolder = async () => {
    if (!selectedInstance) return;
    try { await invoke("open_mods_folder", { instanceId: selectedInstance }); }
    catch (error) { setNotice(`Could not open mods folder: ${String(error)}`); }
  };

  const refreshWorlds = async (instanceId: string = selectedInstance) => {
    if (!instanceId || !desktop) { setWorlds([]); setSelectedWorld(""); return; }
    try {
      const found = await invoke<string[]>("get_instance_worlds", { instanceId });
      setWorlds(found.map((name) => ({ name })));
      setSelectedWorld((current) => found.includes(current) ? current : (found[0] ?? ""));
    } catch (error) {
      setWorlds([]);
      setSelectedWorld("");
      setNotice(`Could not read worlds: ${String(error)}`);
    }
  };

  const searchCatalog = async () => {
    if (!selectedInstance) { setNotice("Choose a profile first."); return; }
    if (catalogType === "world" && catalogSource === "modrinth") { setNotice("Modrinth does not provide a world project type. Choose CurseForge or use Import world ZIP."); return; }
    if (catalogSource === "curseforge" && !curseForgeKeyConfigured) { setNotice("CurseForge needs an approved API key. Use the visible Configure API key button below the source selector."); return; }
    if (!desktop) { setNotice("The package browser is available in the NOVA desktop app."); return; }
    setCatalogLoading(true);
    setCatalogResults([]);
    try {
      const found = catalogSource === "modrinth"
        ? await invoke<CatalogHit[]>("search_modrinth_catalog", { instanceId: selectedInstance, query: catalogQuery.trim(), contentType: catalogType })
        : await invoke<CatalogHit[]>("search_curseforge_catalog", { instanceId: selectedInstance, query: catalogQuery.trim(), contentType: catalogType });
      setCatalogResults(found);
      setNotice(`${found.length} compatible ${catalogType} packages found on ${catalogSource === "modrinth" ? "Modrinth" : "CurseForge"}.`);
    } catch (error) {
      setNotice(`Package search failed: ${String(error)}`);
    } finally { setCatalogLoading(false); }
  };

  const installCatalogItem = async (item: CatalogHit) => {
    if (!selectedInstance) return;
    if (catalogType === "datapack" && !selectedWorld) {
      setNotice("Choose a world before installing a datapack.");
      return;
    }
    setInstallingProject(item.project_id);
    setNotice(`Installing ${item.title}…`);
    try {
      const result = catalogSource === "modrinth"
        ? await invoke<string>("install_modrinth_catalog_item", { instanceId: selectedInstance, projectId: item.project_id, contentType: catalogType, worldName: catalogType === "datapack" ? selectedWorld : null })
        : await invoke<string>("install_curseforge_catalog_item", { instanceId: selectedInstance, projectId: item.project_id, contentType: catalogType, worldName: catalogType === "datapack" ? selectedWorld : null });
      setNotice(result);
      if (catalogType === "modpack") {
        await refreshInstances();
        setPage("Library");
      } else {
        await loadMods(selectedInstance);
        if (catalogType === "datapack" || catalogType === "world") await refreshWorlds(selectedInstance);
        setModTab("installed");
        setInstalledCategory(catalogType === "mod" ? "mod" : catalogType);
      }
    } catch (error) {
      setNotice(`Could not install ${item.title}: ${String(error)}`);
    } finally { setInstallingProject(null); }
  };

  const importWorld = async () => {
    if (!selectedInstance || !desktop) { setNotice("Choose a profile in the NOVA desktop app first."); return; }
    try {
      const selected = await openNativeDialog({
        multiple: false,
        directory: false,
        filters: [{ name: "Minecraft world archive", extensions: ["zip"] }],
      });
      if (typeof selected !== "string") return;
      const filename = selected.split(/[\\/]/).pop() || "Imported world";
      const worldName = filename.replace(/\.zip$/i, "").trim() || "Imported world";
      setWorldImporting(true);
      setNotice(`Importing world ${worldName}…`);
      const result = await invoke<string>("import_world_archive", {
        instanceId: selectedInstance,
        archivePath: selected,
        worldName,
      });
      setNotice(result);
      await refreshWorlds(selectedInstance);
      await loadMods(selectedInstance);
      setInstalledCategory("world");
      setModTab("installed");
    } catch (error) {
      setNotice(`World import failed: ${String(error)}`);
    } finally { setWorldImporting(false); }
  };

  const openWorldsFolder = async () => {
    if (!selectedInstance) return;
    try { await invoke("open_worlds_folder", { instanceId: selectedInstance }); }
    catch (error) { setNotice(`Could not open worlds folder: ${String(error)}`); }
  };

  const loadLogs = async (mode: "nova" | "minecraft" = logMode, instanceId: string = logInstance) => {
    if (!isTauri()) { setLogText("Logs are available in the NOVA desktop application."); return; }
    setLogsLoading(true);
    try {
      const content = mode === "nova"
        ? await invoke<string>("get_nova_logs")
        : instanceId ? await invoke<string>("get_instance_log", { instanceId }) : "Choose a profile to view its latest.log.";
      setLogText(content);
    } catch (error) {
      setLogText(`Could not load logs: ${String(error)}`);
    } finally { setLogsLoading(false); }
  };

  useEffect(() => {
    if (page === "Logs") void loadLogs(logMode, logInstance);
  }, [page, logMode, logInstance]);

  const currentBackground = BACKGROUNDS.find((item) => item.id === backgroundPreset)?.css ?? BACKGROUNDS[0].css;
  const appStyle: CSSProperties = {
    backgroundImage: customBackground
      ? `linear-gradient(180deg,rgba(8,10,18,.78),rgba(8,10,18,.88)),url("${customBackground}")`
      : currentBackground,
  };

  useEffect(() => { localStorage.setItem("nova.background.preset", backgroundPreset); }, [backgroundPreset]);

  const handleWallpaper = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    if (!file.type.startsWith("image/")) { setNotice("Please choose an image file."); return; }
    setWallpaperBusy(true);
    try {
      const dataUrl = await compressImage(file);
      localStorage.setItem("nova.background.custom", dataUrl);
      setCustomBackground(dataUrl);
      setNotice("Your custom background is saved on this device.");
    } catch (error) { setNotice(`Could not use that image: ${String(error)}`); }
    finally { setWallpaperBusy(false); }
  };

  const filteredInstalledContent = useMemo(() => {
    const query = modSearch.trim().toLowerCase();
    return installedContent.filter((item) => item.category === installedCategory).filter((item) =>
      !query || item.display_name.toLowerCase().includes(query) || item.filename.toLowerCase().includes(query) || (item.world_name ?? "").toLowerCase().includes(query)
    );
  }, [installedContent, installedCategory, modSearch]);

  const firstInstance = instances[0];
  const activeProfile = instances.find((instance) => instance.id === selectedInstance) ?? null;
  const beginTitlebarDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (event.button !== 0 || !desktop) return;
    const target = event.target as HTMLElement;
    if (target.closest("button, input, textarea, a, [role='button'], [data-no-drag]")) return;
    void getCurrentWindow().startDragging().catch((error) => {
      console.warn("NOVA window drag could not start:", error);
    });
  };

  return (
    <main className="app-window">
      <header className="nova-titlebar" data-tauri-drag-region onPointerDown={beginTitlebarDrag} onDoubleClick={(event) => { if (!(event.target as HTMLElement).closest("button")) void getCurrentWindow().toggleMaximize(); }}>
        <div className="titlebar-controls" data-tauri-drag-region="false">
          <button className="window-control close" aria-label="Close NOVA" title="Close" onClick={() => void getCurrentWindow().close()}><X size={9} /></button>
          <button className="window-control minimize" aria-label="Minimize NOVA" title="Minimize" onClick={() => void getCurrentWindow().minimize()}><Minus size={9} /></button>
          <button className="window-control maximize" aria-label="Maximize NOVA" title="Maximize / restore" onClick={() => void getCurrentWindow().toggleMaximize()}><Square size={8} /></button>
        </div>
        <div className="titlebar-title" data-tauri-drag-region><span className="titlebar-glyph"><img src="/nova-mark.png" alt="" draggable={false} /></span><span>NOVA</span><span className="titlebar-title-muted">LAUNCHER</span></div>
        <div className="titlebar-drag-space" data-tauri-drag-region />
      </header>

      <div className="app-shell" style={appStyle}>
        <aside className="sidebar">
          <div className="brand-lockup"><div className="brand-mark"><img src="/nova-mark.png" alt="" draggable={false} /></div><div><div className="brand-name">NOVA</div><div className="brand-caption">MINECRAFT CONTROL</div></div></div>
          <div className="sidebar-section-label">WORKSPACE</div>
          <nav className="nav-list" aria-label="Main navigation">
            {NAV.map(({ label, icon: Icon }) => <button key={label} className={`nav-item ${page === label ? "active" : ""}`} onClick={() => setPage(label)}><Icon size={18} /><span>{label}</span>{label === "Library" && <span className="nav-count">{instances.length}</span>}</button>)}
          </nav>
          <button className="new-profile-side" onClick={openCreateModal}><Plus size={16} /> New profile</button>
          <div className="sidebar-bottom">
            <div className="prism-card"><div className="prism-card-top"><span className="status-dot" /><span>PRISM ENGINE</span><ShieldCheck size={15} /></div><strong>{desktop ? "Local connection" : "Preview mode"}</strong><p>{desktop ? "Your original instances stay in Prism." : "Desktop bridge is not active in browser preview."}</p></div>
            <div className="profile-row"><div className="profile-avatar">N</div><div className="profile-copy"><strong>Local player</strong><span>Prism linked</span></div><ChevronDown size={16} className="muted-icon" /></div>
          </div>
        </aside>

        <section className="main-panel">
          <header className="topbar"><div className="breadcrumb"><span>Workspace</span><span className="crumb-slash">/</span><strong>{page}</strong></div><div className="topbar-actions"><Picker className="quick-profile-picker" icon={<Gamepad2 size={14} />} value={selectedInstance} placeholder="Active profile" options={instances.map((instance) => ({ value: instance.id, label: instance.name, meta: instance.id }))} onChange={setSelectedInstance} searchable /><label className="search-box"><Search size={16} /><input value={search} onChange={(event) => setSearch(event.target.value)} placeholder="Search profiles…" /><kbd>⌘ K</kbd></label><div className="topbar-divider" /><div className="online-indicator"><span className="status-dot" />LOCAL</div></div></header>

          <div className="page-content">
            {page === "Home" && <>
              <div className="welcome-row"><div><div className="eyebrow"><span className="eyebrow-line" /> YOUR MINECRAFT SPACE</div><h1>Make it <span>your world.</span></h1><p className="subheading">One place for every version, modpack and adventure.</p></div><button className="icon-button" onClick={() => void refreshInstances()} title="Refresh Prism profiles" disabled={refreshing}>{refreshing ? <LoaderCircle className="spin" size={18} /> : <RefreshCw size={18} />}</button></div>
              <section className="hero-card"><div className="hero-art" aria-hidden="true"><div className="moon" /><div className="pixel-sun" /><div className="mountain mountain-back" /><div className="mountain mountain-mid" /><div className="mountain mountain-front" /><div className="floating-cube cube-one" /><div className="floating-cube cube-two" /></div><div className="hero-content"><div className="hero-tag"><Sparkles size={13} /> NOVA EXPERIENCE</div><h2>Your next<br />adventure awaits.</h2><p>Pick up where you left off or jump into a new world.</p><button className="primary-button" onClick={() => firstInstance && void launchInstance(firstInstance)} disabled={!firstInstance || launching !== null}><Play size={16} fill="currentColor" />{launching ? "Launching…" : firstInstance ? `Play ${firstInstance.name}` : "Create a profile"}<ArrowRight size={16} /></button></div><div className="hero-orbit orbit-one" /><div className="hero-orbit orbit-two" /><div className="hero-version"><span className="version-dot" /> PRISM LINKED</div></section>
              <div className="stats-grid"><div className="stat-card"><div className="stat-icon violet"><Library size={18} /></div><div><span>PROFILES</span><strong>{loading ? "—" : instances.length}</strong><small>From your Prism library</small></div></div><div className="stat-card"><div className="stat-icon blue"><Cpu size={18} /></div><div><span>ENGINE</span><strong>Prism</strong><small>Existing launcher backend</small></div></div><div className="stat-card"><div className="stat-icon green"><ShieldCheck size={18} /></div><div><span>DATA MODE</span><strong>Protected</strong><small>Worlds stay untouched</small></div></div></div>
              <section className="section-block"><div className="section-heading"><div><div className="eyebrow">READY WHEN YOU ARE</div><h3>Recent profiles</h3></div><button className="text-button" onClick={() => setPage("Library")}>View library <ArrowRight size={15} /></button></div>{loading ? <div className="empty-card loading-state"><LoaderCircle className="spin" size={20} /> Reading your Prism library…</div> : instances.length === 0 ? <div className="empty-card"><div className="empty-icon"><FolderOpen size={22} /></div><strong>No profiles yet</strong><p>Create your first Minecraft profile to get started.</p><button className="primary-button compact" onClick={openCreateModal}><Plus size={15} /> Create profile</button></div> : <div className="instance-grid">{instances.slice(0, 3).map((instance, index) => <InstanceCard key={instance.id} instance={instance} index={index} launching={launching === instance.id} onLaunch={() => void launchInstance(instance)} onManage={() => openProfile(instance)} />)}</div>}</section>
            </>}

            {page === "Library" && <><div className="page-title-row"><div><div className="eyebrow">YOUR COLLECTION</div><h1>Instance <span>library.</span></h1><p className="subheading">Your existing Prism profiles, shown in one place.</p></div><div className="title-actions"><button className="secondary-button" onClick={() => void refreshInstances()} disabled={refreshing}><RefreshCw size={15} className={refreshing ? "spin" : ""} /> Refresh</button><button className="primary-button compact" onClick={openCreateModal}><Plus size={15} /> New profile</button></div></div>
              {loading ? <div className="empty-card loading-state"><LoaderCircle className="spin" size={20} /> Loading profiles…</div> : filteredInstances.length ? <div className="instance-grid library-grid">{filteredInstances.map((instance, index) => <InstanceCard key={instance.id} instance={instance} index={index} launching={launching === instance.id} onLaunch={() => void launchInstance(instance)} onManage={() => openProfile(instance)} />)}</div> : <div className="empty-card"><div className="empty-icon"><Search size={22} /></div><strong>{instances.length ? "No matching profiles" : "Your library is empty"}</strong><p>{instances.length ? "Try a different search term." : "Create your first profile to add it to Prism."}</p><button className="primary-button compact" onClick={openCreateModal}><Plus size={15} /> Create profile</button></div>}
            </>}

            {page === "Profile" && activeProfile && <>
              <div className="page-title-row profile-page-heading"><div><div className="eyebrow">PROFILE WORKSPACE</div><h1>Manage <span>profile.</span></h1><p className="subheading">{activeProfile.name} · Edit this instance and manage its content.</p></div><div className="title-actions"><button className="secondary-button" onClick={() => void openProfileFolder()}><FolderOpen size={15} /> Open folder</button><button className="primary-button compact" onClick={() => void launchInstance(activeProfile)} disabled={launching === activeProfile.id}>{launching === activeProfile.id ? <LoaderCircle size={14} className="spin" /> : <Play size={14} fill="currentColor" />} Launch</button></div></div>
              <section className="profile-detail-card">
                <div className="profile-detail-art"><img src="/nova-mark.png" alt="NOVA" draggable={false}/><div><span className="eyebrow">PRISM INSTANCE</span><h2>{activeProfile.name}</h2><p>{activeProfile.id}</p></div></div>
                <div className="profile-rename-row"><label className="field-stack"><span className="field-label-text">PROFILE DISPLAY NAME</span><input value={profileNameDraft} maxLength={48} onChange={(event) => setProfileNameDraft(event.target.value)} placeholder="Profile name" /></label><button className="secondary-button" onClick={() => void renameProfile()} disabled={profileRenameBusy || !profileNameDraft.trim() || profileNameDraft.trim() === activeProfile.name}>{profileRenameBusy ? <LoaderCircle size={14} className="spin" /> : <Check size={14} />} Save name</button></div>
              </section>
              <div className="profile-tools-heading"><div><div className="eyebrow">MANAGE CONTENT</div><h3>Everything for this profile</h3></div><span>Changes apply only to this instance.</span></div>
              <div className="profile-tool-grid">
                <button className="profile-tool-card" onClick={() => openProfileContent("mod", "discover")}><span className="profile-tool-icon violet"><Blocks size={20}/></span><strong>Mods</strong><small>Browse and install compatible mods</small><ArrowRight size={16}/></button>
                <button className="profile-tool-card" onClick={() => openProfileContent("shader", "discover")}><span className="profile-tool-icon blue"><Sparkles size={20}/></span><strong>Shaders</strong><small>Find visual enhancements</small><ArrowRight size={16}/></button>
                <button className="profile-tool-card" onClick={() => openProfileContent("resourcepack", "discover")}><span className="profile-tool-icon amber"><ImagePlus size={20}/></span><strong>Resource packs</strong><small>Change textures and visuals</small><ArrowRight size={16}/></button>
                <button className="profile-tool-card" onClick={() => openProfileContent("datapack", "discover")}><span className="profile-tool-icon green"><Layers size={20}/></span><strong>Datapacks</strong><small>Install into a selected world</small><ArrowRight size={16}/></button>
                <button className="profile-tool-card" onClick={() => openProfileContent("world", "discover")}><span className="profile-tool-icon violet"><Gamepad2 size={20}/></span><strong>Worlds</strong><small>Download or import Java worlds</small><ArrowRight size={16}/></button>
                <button className="profile-tool-card" onClick={() => openProfileContent("modpack", "discover")}><span className="profile-tool-icon blue"><PackageCheck size={20}/></span><strong>Modpacks</strong><small>Create a separate modpack profile</small><ArrowRight size={16}/></button>
              </div>
              <div className="profile-detail-actions"><button className="secondary-button" onClick={() => openProfileContent("mod", "installed")}><SlidersHorizontal size={15}/> Manage installed content</button><button className="secondary-button" onClick={() => { setLogInstance(activeProfile.id); setLogMode("minecraft"); setPage("Logs"); }}><FileText size={15}/> View game logs</button></div>
            </>}

            {page === "Mods" && <>
              <div className="page-title-row">
                <div><div className="eyebrow">NOVA CONTENT HUB</div><h1>Content <span>library.</span></h1><p className="subheading">Mods, shaders, resource packs, datapacks and modpacks — matched to your selected profile.</p></div>
                <button className="secondary-button" onClick={() => { void loadMods(selectedInstance); void refreshWorlds(selectedInstance); }} disabled={!selectedInstance || modsLoading}><RefreshCw size={15} className={modsLoading ? "spin" : ""} /> Refresh</button>
              </div>
              <div className="mod-toolbar mod-toolbar-v2">
                <Picker className="profile-picker" icon={<Gamepad2 size={16} />} value={selectedInstance} placeholder="Choose a profile…" options={instances.map((instance) => ({ value: instance.id, label: instance.name, meta: instance.id }))} onChange={(value) => { setSelectedInstance(value); }} />
                {modTab === "installed" ? <label className="mod-search"><Search size={15} /><input value={modSearch} onChange={(event) => setModSearch(event.target.value)} placeholder="Filter installed content…" /></label> : <form className="mod-search-form" onSubmit={(event) => { event.preventDefault(); void searchCatalog(); }}>
                  <label className="mod-search"><Search size={15} /><input value={catalogQuery} onChange={(event) => setCatalogQuery(event.target.value)} placeholder={`Search ${catalogType === "resourcepack" ? "resource packs" : catalogType === "datapack" ? "datapacks" : `${catalogType}s`} on ${catalogSource === "modrinth" ? "Modrinth" : "CurseForge"}…`} /></label>
                  <button className="primary-button compact" type="submit" disabled={!selectedInstance || catalogLoading}>{catalogLoading ? <LoaderCircle size={14} className="spin" /> : <Search size={14} />} Search</button>
                </form>}
                <button className="secondary-button" onClick={() => void openModsFolder()} disabled={!selectedInstance}><FolderOpen size={15} /> Mods folder</button>
              </div>
              <div className="mod-section-tabs" role="tablist" aria-label="Content manager sections">
                <button className={modTab === "installed" ? "active" : ""} onClick={() => setModTab("installed")}><Blocks size={14} /> Installed content <span>{installedContent.length}</span></button>
                <button className={modTab === "discover" ? "active" : ""} onClick={() => setModTab("discover")}><Search size={14} /> Browse packages <small>{catalogSource.toUpperCase()}</small></button>
              </div>
              <section className="provider-hub" aria-label="Package sources">
                <div className="provider-hub-copy">
                  <span className="eyebrow">PACKAGE SOURCES</span>
                  <strong>Choose where NOVA searches</strong>
                  <small>Selecting a source opens the package browser automatically.</small>
                </div>
                <div className="provider-hub-actions" role="group" aria-label="Choose package source">
                  <button type="button" className={`provider-choice ${catalogSource === "modrinth" ? "active" : ""}`} aria-pressed={catalogSource === "modrinth"} onClick={() => void chooseCatalogSource("modrinth")}>
                    <span className="provider-choice-mark modrinth-mark">M</span>
                    <span className="provider-choice-label"><strong>Modrinth</strong><small>Public catalogue · no key</small></span>
                    {catalogSource === "modrinth" && <Check size={16} />}
                  </button>
                  <button type="button" className={`provider-choice ${catalogSource === "curseforge" ? "active" : ""}`} aria-pressed={catalogSource === "curseforge"} onClick={() => void chooseCatalogSource("curseforge")}>
                    <span className="provider-choice-mark curseforge-mark">C</span>
                    <span className="provider-choice-label"><strong>CurseForge</strong><small>{curseForgeKeyChecking ? "Checking connection…" : curseForgeKeyConfigured ? "Key saved · approval required" : "Requires your API key"}</small></span>
                    {catalogSource === "curseforge" && <Check size={16} />}
                  </button>
                </div>
              </section>
              {catalogSource === "curseforge" && curseForgeStatusLoaded && !curseForgeKeyConfigured && <div className="provider-notice">
                <div><strong>Connect CurseForge</strong><span>CurseForge requires your own approved API key. NOVA does not include or share a key.</span></div>
                <button type="button" className="secondary-button" onClick={() => setPage("Settings")}>Configure API key <ArrowRight size={14} /></button>
              </div>}
              {catalogType === "world" && catalogSource === "modrinth" && <div className="provider-notice provider-notice-muted">
                <div><strong>World downloads</strong><span>Modrinth has no world project type. Choose CurseForge or import a Java world ZIP.</span></div>
                <button type="button" className="secondary-button" onClick={() => void importWorld()}><Plus size={14} /> Import ZIP</button>
              </div>}
              {!selectedInstance ? <div className="empty-card"><div className="empty-icon"><Gamepad2 size={22} /></div><strong>Select a profile</strong><p>Choose a Minecraft profile before browsing or managing content.</p></div> : modTab === "installed" ? (
                <>
                <div className="installed-category-tabs" role="tablist" aria-label="Installed content type">
                  {([['mod','Mods'],['shader','Shaders'],['resourcepack','Resource packs'],['datapack','Datapacks'],['world','Worlds']] as [InstalledCategory,string][]).map(([category,label]) => {
                    const count = installedContent.filter((item) => item.category === category).length;
                    return <button key={category} className={installedCategory === category ? "active" : ""} onClick={() => { setInstalledCategory(category); setModSearch(""); }}><span>{label}</span><b>{count}</b></button>;
                  })}
                </div>
                {modsLoading ? <div className="empty-card loading-state"><LoaderCircle className="spin" size={20} /> Reading installed content…</div> : filteredInstalledContent.length ? <div className="mods-list">{filteredInstalledContent.map((item) => <article className={`mod-row ${item.enabled ? "" : "mod-disabled"}`} key={`${item.category}:${item.world_name ?? ""}:${item.filename}`}>
                  <div className="mod-icon">{item.category === "mod" ? <Blocks size={18} /> : item.category === "shader" ? <Sparkles size={18} /> : item.category === "resourcepack" ? <ImagePlus size={18} /> : item.category === "datapack" ? <Layers size={18} /> : <Gamepad2 size={18} />}</div>
                  <div className="mod-copy"><strong>{item.display_name}</strong><span>{item.category === "datapack" && item.world_name ? `World: ${item.world_name} · ` : ""}{item.filename}{item.size_bytes ? ` · ${formatBytes(item.size_bytes)}` : ""}</span></div>
                  {item.category === "world" ? <span className="mod-state enabled">World save</span> : <><span className={`mod-state ${item.enabled ? "enabled" : "disabled"}`}>{item.enabled ? "Enabled" : "Disabled"}</span><button className={`toggle-button ${item.enabled ? "on" : ""}`} onClick={() => void toggleInstalledContent(item)} disabled={modBusy === item.filename} aria-label={`${item.enabled ? "Disable" : "Enable"} ${item.display_name}`}>{modBusy === item.filename ? <LoaderCircle size={16} className="spin" /> : <span />}</button></>}
                </article>)}</div> : <div className="empty-card"><div className="empty-icon">{installedCategory === "world" ? <Gamepad2 size={22} /> : <Blocks size={22} />}</div><strong>{installedCategory === "world" ? "No worlds in this profile" : `No ${installedCategory === "resourcepack" ? "resource packs" : `${installedCategory}s`} installed`}</strong><p>{installedCategory === "world" ? "Import a Java world from the Worlds tab in Browse packages." : "Browse compatible content and install it directly into this profile."}</p><button className="primary-button compact" onClick={() => { setModTab("discover"); setCatalogType(installedCategory === "world" ? "world" : installedCategory); }}><Search size={14} /> Browse content</button></div>}
              </>
              ) : <section className="catalog-v3">
                <div className="catalog-type-grid" role="tablist" aria-label="Package type">
                  {([['mod','Mods'],['shader','Shaders'],['resourcepack','Resource packs'],['datapack','Datapacks'],['modpack','Modpacks'],['world','Worlds']] as [CatalogType,string][]).map(([type,label]) => <button key={type} className={`catalog-type-button ${catalogType === type ? "active" : ""}`} onClick={() => { setCatalogType(type); setCatalogResults([]); if (type === "world" || type === "datapack") void refreshWorlds(selectedInstance); }}><span>{type === "mod" ? "MOD" : type === "shader" ? "SHADER" : type === "resourcepack" ? "PACK" : type === "datapack" ? "DATA" : type === "modpack" ? "MODPACK" : "WORLD"}</span>{label}</button>)}
                </div>
                {catalogType === "world" ? <div className="world-import-panel">
                  <div className="catalog-section-heading"><div><span className="modrinth-kicker">WORLD LIBRARY</span><h3>Bring new worlds into NOVA.</h3><p>Import a Java world from ZIP, or search downloadable Minecraft worlds on CurseForge.</p></div><button className="primary-button compact" onClick={() => void importWorld()} disabled={worldImporting}>{worldImporting ? <LoaderCircle size={14} className="spin" /> : <Plus size={14} />} Import world ZIP</button></div>
                  {catalogSource === "curseforge" && (catalogLoading ? <div className="empty-card loading-state"><LoaderCircle className="spin" size={20} /> Searching CurseForge worlds…</div> : catalogResults.length ? <div className="catalog-results-grid">{catalogResults.map((item) => <article className="catalog-result-card" key={item.project_id}><div className="catalog-result-head">{item.icon_url ? <img className="catalog-project-image" src={item.icon_url} alt="" /> : <div className="catalog-project-fallback"><Gamepad2 size={18} /></div>}<div className="catalog-project-copy"><strong>{item.title}</strong><span>by {item.author} · {item.downloads.toLocaleString("de-DE")} downloads</span></div></div><p>{item.description || "No description provided."}</p><div className="catalog-result-foot"><span>CURSEFORGE · {item.slug}</span><button className="primary-button compact" onClick={() => void installCatalogItem(item)} disabled={installingProject !== null}>{installingProject === item.project_id ? <LoaderCircle size={14} className="spin" /> : <Plus size={14} />}{installingProject === item.project_id ? "Installing…" : "Download world"}</button></div></article>)}</div> : <div className="catalog-empty">Choose CurseForge, enter a search term and press Search to find worlds.</div>)}
                  <div className="world-list">{worlds.length ? worlds.map((world) => <div className="world-row" key={world.name}><div className="world-row-icon"><Gamepad2 size={18} /></div><div><strong>{world.name}</strong><span>Saved in this profile</span></div></div>) : <div className="catalog-empty">No worlds found in this profile yet. Import a world ZIP to add one.</div>}</div>
                  <div className="catalog-note">World archives are imported as ZIP files. Modrinth has no dedicated world project type; CurseForge world downloads are supported when an approved API key is configured.</div>
                  <button className="secondary-button" onClick={() => void openWorldsFolder()}><FolderOpen size={14} /> Open worlds folder</button>
                </div> : <>
                  {catalogType === "datapack" && <div className="datapack-world-picker"><span className="field-label-text">INSTALL INTO WORLD</span><Picker value={selectedWorld} placeholder="Choose a world…" options={worlds.map((world) => ({ value: world.name, label: world.name, meta: "Minecraft save" }))} onChange={setSelectedWorld} disabled={!worlds.length} searchable /><span className="field-hint">Datapacks are installed into the selected world's datapacks folder.</span></div>}
                  <div className="catalog-results-heading"><div><span className="modrinth-kicker">{catalogSource === "modrinth" ? "OFFICIAL MODRINTH API" : "OFFICIAL CURSEFORGE API"}</span><h3>{catalogType === "mod" ? "Discover mods" : catalogType === "shader" ? "Discover shaders" : catalogType === "resourcepack" ? "Discover resource packs" : catalogType === "datapack" ? "Discover datapacks" : "Discover modpacks"}</h3><p>Results are filtered for the selected Minecraft profile where the source provides compatibility metadata.</p></div><div className="modrinth-badge">{catalogSource.toUpperCase()} <span>API</span></div></div>
                  {catalogLoading ? <div className="empty-card loading-state"><LoaderCircle className="spin" size={20} /> Searching compatible packages…</div> : catalogResults.length ? <div className="catalog-results-grid">{catalogResults.map((item) => <article className="catalog-result-card" key={item.project_id}><div className="catalog-result-head">{item.icon_url ? <img className="catalog-project-image" src={item.icon_url} alt="" /> : <div className="catalog-project-fallback"><Blocks size={18} /></div>}<div className="catalog-project-copy"><strong>{item.title}</strong><span>by {item.author} · {item.downloads.toLocaleString("de-DE")} downloads</span></div></div><p>{item.description || "No description provided."}</p><div className="catalog-result-foot"><span>{catalogSource.toUpperCase()} · {item.slug}</span><button className="primary-button compact" onClick={() => void installCatalogItem(item)} disabled={installingProject !== null || (catalogType === "datapack" && !selectedWorld)}>{installingProject === item.project_id ? <LoaderCircle size={14} className="spin" /> : <Plus size={14} />}{installingProject === item.project_id ? "Installing…" : catalogType === "modpack" ? "Install as profile" : "Install"}</button></div></article>)}</div> : <div className="empty-card"><div className="empty-icon"><Search size={22} /></div><strong>Search the Modrinth catalogue</strong><p>Search for a {catalogType === "resourcepack" ? "resource pack" : catalogType} to see compatible results here.</p></div>}
                  <div className="catalog-note">{catalogSource === "modrinth" ? "Source: Modrinth. Mods require a compatible Fabric, Forge, NeoForge or Quilt profile. Shaders, resource packs and datapacks are installed into the matching profile folders." : "Source: CurseForge. Search and downloads require an approved API key. Files are checked against the file size and SHA-1 metadata returned by CurseForge."}</div>
                </>}
              </section>}
            </>}

            {page === "Logs" && <>
              <div className="page-title-row"><div><div className="eyebrow">DIAGNOSTICS</div><h1>Activity <span>logs.</span></h1><p className="subheading">Review NOVA events and the latest Minecraft game log.</p></div><button className="secondary-button" onClick={() => void loadLogs()} disabled={logsLoading}><RefreshCw size={15} className={logsLoading ? "spin" : ""} /> Refresh</button></div>
              <div className="logs-toolbar">
                <div className="log-tabs" role="tablist" aria-label="Log source">
                  <button className={logMode === "nova" ? "active" : ""} onClick={() => setLogMode("nova")}><Sparkles size={14} /> NOVA app</button>
                  <button className={logMode === "minecraft" ? "active" : ""} onClick={() => setLogMode("minecraft")}><Gamepad2 size={14} /> Minecraft</button>
                </div>
                {logMode === "minecraft" && <Picker className="log-profile-picker" icon={<Gamepad2 size={15} />} value={logInstance} placeholder="Choose a profile…" options={instances.map((instance) => ({ value: instance.id, label: instance.name }))} onChange={setLogInstance} />}
                <div className="logs-actions"><button className="secondary-button" onClick={() => void loadLogs()} disabled={logsLoading}><RefreshCw size={14} /> Reload</button><button className="secondary-button" onClick={() => void navigator.clipboard.writeText(logText).then(() => setNotice("Log copied to clipboard.")).catch(() => setNotice("Clipboard access was unavailable."))} disabled={!logText}><Copy size={14} /> Copy log</button></div>
              </div>
              <section className="log-panel"><div className="log-panel-head"><div><span className="log-live-dot" />{logMode === "nova" ? "NOVA APPLICATION LOG" : "MINECRAFT LATEST.LOG"}</div><span>{logText ? `${logText.split("\n").length} lines` : "No content"}</span></div><pre className="log-output">{logsLoading ? "Loading log file…" : (logText || "No log content available yet.")}</pre></section>
            </>}

            {page === "Settings" && <><div className="page-title-row"><div><div className="eyebrow">PERSONALISE NOVA</div><h1>Your <span>space.</span></h1><p className="subheading">Make the launcher feel like yours.</p></div></div>
              <section className="settings-section"><div className="settings-section-title"><div className="settings-section-icon"><Palette size={18} /></div><div><h3>Appearance</h3><p>Choose a background or use your own wallpaper.</p></div></div><div className="background-grid">{BACKGROUNDS.map((item) => <button key={item.id} className={`background-option ${!customBackground && backgroundPreset === item.id ? "selected" : ""}`} onClick={() => { setCustomBackground(""); localStorage.removeItem("nova.background.custom"); setBackgroundPreset(item.id); }}><span className="background-swatch" style={{ background: item.preview }} /><span>{item.name}</span>{!customBackground && backgroundPreset === item.id && <Check size={15} />}</button>)}</div>
                <div className="wallpaper-actions"><label className="upload-wallpaper"><input type="file" accept="image/*" onChange={(event) => void handleWallpaper(event)} /><ImagePlus size={16} /> {wallpaperBusy ? "Preparing image…" : "Choose your own wallpaper"}</label>{customBackground && <button className="text-button" onClick={() => { setCustomBackground(""); localStorage.removeItem("nova.background.custom"); setNotice("Custom wallpaper removed."); }}>Remove custom wallpaper</button>}<span className="wallpaper-note">Images are resized and stored locally in NOVA.</span></div>
              </section>
              <section className="settings-section curseforge-settings"><div className="settings-section-title"><div className="settings-section-icon"><CloudDownload size={18} /></div><div><h3>CurseForge catalogue</h3><p>Optional connection for CurseForge search and downloads. NOVA stores the key locally with owner-only permissions; access still depends on CurseForge approval.</p></div><span className={`setting-state ${curseForgeKeyConfigured ? "connected" : ""}`}>{curseForgeKeyConfigured ? "Key saved" : "Not configured"}</span></div><div className="curseforge-key-row"><input type="password" autoComplete="off" value={curseForgeKeyInput} onChange={(event) => setCurseForgeKeyInput(event.target.value)} placeholder={curseForgeKeyConfigured ? "Enter a replacement API key…" : "Paste an approved CurseForge API key"} /><button className="primary-button compact" onClick={() => void saveCurseForgeKey()} disabled={curseForgeKeySaving || !curseForgeKeyInput.trim()}>{curseForgeKeySaving ? <LoaderCircle size={14} className="spin" /> : <Check size={14} />} Save key</button><a className="text-button external-link" href="https://docs.curseforge.com/rest-api/" target="_blank" rel="noreferrer"><ExternalLink size={13}/> API access info</a></div><p className="curseforge-disclaimer">CurseForge access is subject to approval by CurseForge. NOVA does not ship a shared key, and the key is never sent to Modrinth or logged.</p></section>
              <section className="settings-section"><div className="settings-section-title"><div className="settings-section-icon"><Gamepad2 size={18} /></div><div><h3>Seamless game launch</h3><p>Use Prism's own close-after-launch options so its window closes when Minecraft is ready.</p></div></div><div className="setting-row"><div className="setting-icon"><Zap size={18} /></div><div className="setting-copy"><strong>Hide the Prism window after launch</strong><span>NOVA backs up prismlauncher.cfg, then enables Prism's built-in CloseAfterLaunch and QuitAfterGameStop settings.</span></div><button className="secondary-button" onClick={async () => { try { const result = await invoke<string>("configure_prism_auto_close"); setNotice(result); } catch (error) { setNotice(`Could not configure Prism auto-close: ${String(error)}`); } }}>Enable</button></div></section>
              <section className="settings-section"><div className="settings-section-title"><div className="settings-section-icon"><ShieldCheck size={18} /></div><div><h3>Prism connection</h3><p>Your launcher data stays where Prism already stores it.</p></div></div><div className="settings-list"><div className="setting-row"><div className="setting-icon"><HardDrive size={18} /></div><div className="setting-copy"><strong>Prism data directory</strong><span>~/.var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher</span></div><span className="setting-state">Detected</span></div><div className="setting-row"><div className="setting-icon"><Monitor size={18} /></div><div className="setting-copy"><strong>Desktop runtime</strong><span>Tauri 2 · React · TypeScript · Rust</span></div><span className="setting-state">Linux</span></div></div></section>
            </>}

            <footer className="status-bar"><div className="status-message"><span className="status-dot" />{notice}</div><div className="status-right"><span><Zap size={13} /> NOVA</span><span className="status-separator">·</span><span>BUILD 0.9.0</span></div></footer>
          </div>
        </section>
      </div>

      {showCreate && <div className="modal-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget && !creating) setShowCreate(false); }}>
        <section className="create-modal create-modal-wide" role="dialog" aria-modal="true" aria-labelledby="create-title">
          <div className="modal-heading"><div className="modal-icon"><Plus size={19} /></div><button className="modal-close" onClick={() => setShowCreate(false)} disabled={creating} aria-label="Close"><X size={17} /></button><div className="eyebrow">NOVA PROFILE BUILDER</div><h2 id="create-title">Create your <span>instance.</span></h2><p>Choose the Minecraft release and mod loader. NOVA creates the profile directly in your Prism library.</p></div>
          <label className="field-label">PROFILE NAME<input value={profileName} maxLength={48} onChange={(event) => setProfileName(event.target.value)} placeholder="My Minecraft profile" /></label>
          <div className="profile-builder-grid">
            <div className="field-stack"><span className="field-label-text">MINECRAFT VERSION</span><Picker className="builder-picker" value={minecraftVersion} placeholder={versionsLoading ? "Loading versions…" : "Choose Minecraft version"} options={minecraftVersions.map((version) => ({ value: version, label: version, meta: "Official release" }))} onChange={(version) => { setMinecraftVersion(version); if (loader !== "vanilla") void loadLoaderVersions(loader, version); }} disabled={versionsLoading || !minecraftVersions.length} searchable /><span className="field-hint">{versionsLoading ? "Fetching official releases…" : `${minecraftVersions.length} releases available`}</span></div>
            <div className="field-stack"><span className="field-label-text">MOD LOADER</span><Picker className="builder-picker" value={loader} placeholder="Choose mod loader" options={[{ value: "vanilla", label: "Vanilla", meta: "No mod loader" }, { value: "fabric", label: "Fabric", meta: "Lightweight · broad mod support" }, { value: "forge", label: "Forge", meta: "Classic mod ecosystem" }, { value: "neoforge", label: "NeoForge", meta: "Modern Forge successor" }, { value: "quilt", label: "Quilt", meta: "Community loader" }]} onChange={(value) => { const kind = value as LoaderKind; setLoader(kind); setLoaderVersions([]); setLoaderVersion(""); if (kind !== "vanilla") void loadLoaderVersions(kind, minecraftVersion); }} /></div>
          </div>
          {loader !== "vanilla" && <div className="field-stack loader-version-field"><span className="field-label-text">{loader.toUpperCase()} VERSION</span><Picker className="builder-picker" value={loaderVersion} placeholder={loaderVersionsLoading ? `Loading ${loader} versions…` : "Choose loader version"} options={loaderVersions.map((version) => ({ value: version, label: loader === "forge" ? version.replace(`${minecraftVersion}-`, "") : version, meta: loader === "forge" ? version : `Minecraft ${minecraftVersion}` }))} onChange={setLoaderVersion} disabled={loaderVersionsLoading || !loaderVersions.length} searchable /><span className="field-hint">{loaderVersionsLoading ? "Checking compatible releases…" : loaderVersions.length ? `${loaderVersions.length} compatible versions` : "No compatible versions found for this Minecraft release."}</span></div>}
          <div className="profile-summary"><div className="summary-icon"><ShieldCheck size={17} /></div><div><strong>{minecraftVersion || "Minecraft version pending"} · {loader === "vanilla" ? "Vanilla" : loader[0].toUpperCase() + loader.slice(1)}</strong><span>Created locally in Prism · existing profiles and worlds stay unchanged</span></div><span className="summary-status">NOVA</span></div>
          <div className="modal-actions"><button className="secondary-button" onClick={() => setShowCreate(false)} disabled={creating}>Cancel</button><button className="primary-button" onClick={() => void createProfile()} disabled={creating || !profileName.trim() || !minecraftVersion || (loader !== "vanilla" && !loaderVersion)}>{creating ? <LoaderCircle size={16} className="spin" /> : <Plus size={16} />}{creating ? "Creating profile…" : "Create profile"}</button></div>
        </section>
      </div>}
    </main>
  );
}


function Picker({ value, options, onChange, placeholder, icon, className = "", searchable = false, disabled = false }: {
  value: string; options: PickerOption[]; onChange: (value: string) => void; placeholder: string;
  icon?: ReactNode; className?: string; searchable?: boolean; disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const root = useRef<HTMLDivElement>(null);
  const selected = options.find((option) => option.value === value);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? options.filter((option) => `${option.label} ${option.meta ?? ""}`.toLowerCase().includes(q)) : options;
  }, [options, query]);
  useEffect(() => {
    if (!open) return;
    const close = (event: PointerEvent) => { if (root.current && !root.current.contains(event.target as Node)) setOpen(false); };
    const key = (event: KeyboardEvent) => { if (event.key === "Escape") setOpen(false); };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", key);
    return () => { document.removeEventListener("pointerdown", close); document.removeEventListener("keydown", key); };
  }, [open]);
  return <div className={`picker-root ${className}`} ref={root}>
    <button type="button" className={`picker-trigger ${open ? "is-open" : ""}`} aria-haspopup="listbox" aria-expanded={open} disabled={disabled} onClick={() => { setOpen((state) => !state); setQuery(""); }}>
      {icon && <span className="picker-leading-icon">{icon}</span>}<span className={`picker-value ${selected ? "" : "placeholder"}`}>{selected?.label ?? placeholder}</span><ChevronDown size={15} className={`picker-chevron ${open ? "rotated" : ""}`} />
    </button>
    {open && <div className="picker-menu" role="listbox">
      {searchable && <div className="picker-search"><Search size={14} /><input autoFocus value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search options…" /></div>}
      <div className="picker-options">{filtered.length ? filtered.map((option) => <button type="button" role="option" aria-selected={value === option.value} key={option.value} className={`picker-option ${value === option.value ? "selected" : ""}`} onClick={() => { onChange(option.value); setOpen(false); setQuery(""); }}><span className="picker-option-copy"><strong>{option.label}</strong>{option.meta && <small>{option.meta}</small>}</span>{value === option.value && <Check size={15} />}</button>) : <div className="picker-empty">No matching options</div>}</div>
    </div>}
  </div>;
}

async function compressImage(file: File): Promise<string> {
  const objectUrl = URL.createObjectURL(file);
  try {
    const image = new Image();
    image.src = objectUrl;
    await new Promise<void>((resolve, reject) => { image.onload = () => resolve(); image.onerror = () => reject(new Error("Image could not be opened.")); });
    const scale = Math.min(1, 2200 / Math.max(image.naturalWidth, image.naturalHeight));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
    canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
    const context = canvas.getContext("2d");
    if (!context) throw new Error("Image processing is unavailable.");
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob((value) => value ? resolve(value) : reject(new Error("Image compression failed.")), "image/webp", 0.82));
    return await new Promise<string>((resolve, reject) => { const reader = new FileReader(); reader.onload = () => typeof reader.result === "string" ? resolve(reader.result) : reject(new Error("Could not read image.")); reader.onerror = () => reject(new Error("Could not read image.")); reader.readAsDataURL(blob); });
  } finally { URL.revokeObjectURL(objectUrl); }
}

function InstanceCard({ instance, index, launching, onLaunch, onManage }: { instance: PrismInstance; index: number; launching: boolean; onLaunch: () => void; onManage: () => void }) {
  const palettes = ["instance-art-purple", "instance-art-blue", "instance-art-amber"];
  return <article className="instance-card">
    <button type="button" className={`instance-art ${palettes[index % palettes.length]}`} onClick={onManage} aria-label={`Manage ${instance.name}`}><div className="art-grid" /><div className="art-cube"><span /><span /><span /></div><div className="instance-number">{String(index + 1).padStart(2, "0")}</div><span className="instance-type">PRISM INSTANCE</span><span className="instance-manage-overlay"><Pencil size={14}/> Manage profile</span></button>
    <div className="instance-info"><div className="instance-title-row"><div><h4><button type="button" className="instance-name-button" onClick={onManage}>{instance.name}</button></h4><span className="instance-id">{instance.id}</span></div><span className="instance-ready"><span className="status-dot" /> READY</span></div><div className="instance-card-actions"><button className="card-manage-button" onClick={onManage}><Pencil size={14}/> Manage</button><button className="card-play-button" onClick={onLaunch} disabled={launching}>{launching ? <LoaderCircle size={15} className="spin" /> : <Play size={15} fill="currentColor" />}{launching ? "Starting" : "Launch instance"}</button></div></div></article>;
}

export default App;
