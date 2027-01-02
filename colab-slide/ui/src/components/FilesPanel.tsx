import { Button, InlineConfirm, Popover } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { copyText, fmtSize, parentPath } from "../format";
import {
  ArrowUpIcon,
  CloseIcon,
  CopyIcon,
  DownloadIcon,
  FileIcon,
  FolderIcon,
  NotebookIcon,
  PlusIcon,
  RefreshIcon,
  UploadIcon,
} from "../icons";
import { highlightCode } from "../markdown";
import {
  callUiAction,
  filesBySessionSig,
  loadFiles,
  openNotebook,
  overviewSig,
  saveSettings,
  showToast,
} from "../state";

const EMPTY_FILES = { path: "content", items: [], loading: false, error: null as string | null, loaded: false };

const PREVIEWABLE_EXTS = new Set([
  "py",
  "json",
  "txt",
  "md",
  "log",
  "yaml",
  "yml",
  "toml",
  "csv",
  "tsv",
  "sh",
  "bash",
  "cfg",
  "ini",
  "env",
  "sql",
  "js",
  "ts",
  "tsx",
  "jsx",
  "css",
  "html",
  "xml",
  "rs",
  "go",
  "c",
  "cpp",
  "h",
]);
const PREVIEWABLE_BASENAMES = new Set(["makefile", "dockerfile", "readme", "license", "requirements.txt"]);
const CODE_HIGHLIGHT_EXTS = new Set(["py", "sh", "bash", "json", "js", "ts", "tsx", "jsx", "yaml", "yml", "toml", "rs", "sql"]);

function isPreviewableFile(name: string): boolean {
  const lower = name.toLowerCase();
  if (PREVIEWABLE_BASENAMES.has(lower)) return true;
  const dot = lower.lastIndexOf(".");
  if (dot <= 0) return false;
  return PREVIEWABLE_EXTS.has(lower.slice(dot + 1));
}

function shouldHighlightFile(name: string): boolean {
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return false;
  return CODE_HIGHLIGHT_EXTS.has(name.slice(dot + 1).toLowerCase());
}

interface PreviewState {
  name: string;
  path: string;
  loading: boolean;
  content: string | null;
  truncated: boolean;
  size: number | null;
  error: string | null;
}

export function FilesPanel({
  sessionName,
  onOpenNotebook,
}: {
  sessionName: string;
  onOpenNotebook?: () => void;
}) {
  const st = filesBySessionSig.value[sessionName] || EMPTY_FILES;
  const { path, items, loading, error, loaded } = st;
  const savedDlDir = overviewSig.value?.settings.downloadDir || "~/Downloads";
  const [confirmRm, setConfirmRm] = useState<string | null>(null);
  const [dlTarget, setDlTarget] = useState<string>(savedDlDir);
  const [showDlPop, setShowDlPop] = useState<boolean>(false);
  const [filterText, setFilterText] = useState<string>("");
  const [showUpload, setShowUpload] = useState<boolean>(false);
  const [uploadLocal, setUploadLocal] = useState<string>("");
  const [uploading, setUploading] = useState<boolean>(false);
  const [showMkdir, setShowMkdir] = useState<boolean>(false);
  const [mkdirName, setMkdirName] = useState<string>("");
  const [creatingDir, setCreatingDir] = useState<boolean>(false);
  const [preview, setPreview] = useState<PreviewState | null>(null);

  useEffect(() => {
    setDlTarget(savedDlDir);
  }, [savedDlDir]);

  useEffect(() => {
    if (!loaded && !loading) {
      void loadFiles(sessionName, path || "content");
    }
  }, [sessionName, loaded, loading, path]);

  const persistDlDir = () => {
    const clean = dlTarget.trim() || "~/Downloads";
    if (clean !== savedDlDir) {
      void saveSettings({ downloadDir: clean }, "Download folder saved.");
    }
    setShowDlPop(false);
  };

  const download = async (remotePath: string, isDir: boolean) => {
    const base = remotePath.split("/").filter(Boolean).pop() || "artifact";
    const targetDir = dlTarget.trim().replace(/\/+$/, "") || "~/Downloads";
    const localPath = `${targetDir}/${isDir ? `${base}.tar.gz` : base}`;
    try {
      const res = await callUiAction<{ localPath: string }>("files_op", {
        sessionName,
        fileAction: "download",
        remotePath,
        localPath,
        tarGz: isDir,
      });
      showToast(`Downloaded -> ${res.localPath}`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const doUpload = async () => {
    const localPath = uploadLocal.trim();
    if (!localPath) {
      showToast("Enter a local file path to upload.");
      return;
    }
    const base = localPath.split(/[\\/]/).filter(Boolean).pop() || "upload";
    const cleanDir = (path || "content").replace(/^\/+|\/+$/g, "") || "content";
    const remotePath = `${cleanDir}/${base}`;
    setUploading(true);
    try {
      await callUiAction("files_op", {
        sessionName,
        fileAction: "upload",
        localPath,
        remotePath,
      });
      setUploadLocal("");
      setShowUpload(false);
      showToast(`Uploaded -> /${remotePath}`);
      await loadFiles(sessionName, cleanDir);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      setUploading(false);
    }
  };

  const doMkdir = async () => {
    const folder = mkdirName.trim().replace(/^\/+|\/+$/g, "");
    if (!folder) {
      showToast("Enter a folder name.");
      return;
    }
    const cleanDir = (path || "content").replace(/^\/+|\/+$/g, "") || "content";
    const remotePath = `${cleanDir}/${folder}`;
    setCreatingDir(true);
    try {
      const res = await callUiAction<{ ok?: boolean; error?: string }>("files_op", {
        sessionName,
        fileAction: "mkdir",
        remotePath,
      });
      if (res.ok === false) throw new Error(res.error || "Failed to create folder.");
      setMkdirName("");
      setShowMkdir(false);
      showToast(`Created /${remotePath}`, "ok");
      await loadFiles(sessionName, cleanDir);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      setCreatingDir(false);
    }
  };

  const openPreview = async (name: string, remotePath: string) => {
    setPreview({
      name,
      path: remotePath,
      loading: true,
      content: null,
      truncated: false,
      size: null,
      error: null,
    });
    try {
      const res = await callUiAction<{
        ok?: boolean;
        content?: string;
        truncated?: boolean;
        size?: number;
        error?: string;
      }>("files_op", {
        sessionName,
        fileAction: "preview",
        remotePath,
        maxBytes: 65536,
      });
      if (res.ok === false || typeof res.content !== "string") {
        throw new Error(res.error || "Preview unavailable.");
      }
      setPreview({
        name,
        path: remotePath,
        loading: false,
        content: res.content,
        truncated: Boolean(res.truncated),
        size: typeof res.size === "number" ? res.size : null,
        error: null,
      });
    } catch (err) {
      setPreview({
        name,
        path: remotePath,
        loading: false,
        content: null,
        truncated: false,
        size: null,
        error: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const remove = async (remotePath: string) => {
    try {
      await callUiAction("files_op", { sessionName, fileAction: "rm", remotePath });
      setConfirmRm(null);
      if (preview?.path === remotePath) setPreview(null);
      showToast("Deleted.");
      await loadFiles(sessionName, path);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const openRemoteNb = (nbPath: string) => {
    void openNotebook(sessionName, "remote", nbPath);
    onOpenNotebook?.();
  };

  const copyRemotePath = async () => {
    const ok = await copyText(`/${path.replace(/^\/+/, "")}`);
    showToast(ok ? "Copied remote path." : "Copy failed.");
  };

  const segments = (path || "content").split("/").filter(Boolean);
  const q = filterText.trim().toLowerCase();
  const visibleItems = q ? items.filter((it) => it.name.toLowerCase().includes(q)) : items;

  return (
    <div class="files-embedded">
      <div class="files-controls">
        <div class="files-crumb-bar" title={`/${path}`}>
          <div class="files-crumb-left">
            <FolderIcon size={14} />
            <div class="crumbs">
              {segments.map((seg, i) => {
                const target = segments.slice(0, i + 1).join("/");
                const isLast = i === segments.length - 1;
                return (
                  <span key={target} class="crumb-item">
                    {i > 0 && <span class="crumb-sep">/</span>}
                    <button
                      type="button"
                      class={`crumb-btn ${isLast ? "is-cur" : ""}`}
                      onClick={() => void loadFiles(sessionName, target)}
                    >
                      {seg}
                    </button>
                  </span>
                );
              })}
            </div>
            <button
              type="button"
              class="icon-act-btn"
              onClick={() => void copyRemotePath()}
              title="Copy path"
              aria-label="Copy remote path"
            >
              <CopyIcon size={12} />
            </button>
          </div>
          <Button
            variant="ghost"
            iconOnly
            size="xs"
            class="files-icon-btn"
            aria-busy={loading}
            onClick={() => {
              if (!loading) void loadFiles(sessionName, path);
            }}
            title="Refresh directory"
            aria-label="Refresh directory"
          >
            <RefreshIcon size={14} class={loading ? "cs-spin-smooth" : undefined} />
          </Button>
        </div>

        <div class="panel-toolbar">
          <Button variant="subtle" size="xs" class="files-nav-btn" onClick={() => void loadFiles(sessionName, "content")}>/content</Button>
          <Button variant="subtle" size="xs" class="files-nav-btn" onClick={() => void loadFiles(sessionName, "content/drive/MyDrive")} title="Browse Google Drive (mount Drive first if empty)">Drive</Button>
          <Button
            variant="subtle"
            iconOnly
            size="xs"
            class="files-icon-btn"
            onClick={() => void loadFiles(sessionName, parentPath(path))}
            title="Parent folder"
            aria-label="Parent folder"
          >
            <ArrowUpIcon size={12} />
          </Button>
          <Button
            variant={showMkdir ? "primary" : "subtle"}
            size="xs"
            class="files-nav-btn"
            onClick={() => {
              setShowMkdir(!showMkdir);
              if (!showMkdir) setShowUpload(false);
            }}
            title="Create a new folder in current directory"
          >
            <PlusIcon size={12} />
            <span>Folder</span>
          </Button>
          <Button
            variant={showUpload ? "primary" : "subtle"}
            size="xs"
            class="files-nav-btn"
            onClick={() => {
              setShowUpload(!showUpload);
              if (!showUpload) setShowMkdir(false);
            }}
            title="Upload local file to current directory"
          >
            <UploadIcon size={12} />
            <span>Upload</span>
          </Button>
          <input
            class="input xs files-filter"
            placeholder="Filter…"
            value={filterText}
            onInput={(e) => setFilterText((e.target as HTMLInputElement).value)}
          />
          <Popover
            open={showDlPop}
            onOpenChange={setShowDlPop}
            align="end"
            class="dl-pop-card"
            trigger={
              <Button
                variant={showDlPop ? "primary" : "ghost"}
                iconOnly
                size="xs"
                class="files-icon-btn"
                onClick={() => setShowDlPop((v) => !v)}
                aria-expanded={showDlPop}
                title={`Download folder: ${savedDlDir}`}
                aria-label="Configure download folder"
              >
                <DownloadIcon size={12} />
              </Button>
            }
          >
            <div class="dl-pop-title">Download Folder</div>
            <div class="dl-pop-row">
              <input
                class="input xs grow"
                value={dlTarget}
                onInput={(e) => setDlTarget((e.target as HTMLInputElement).value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") persistDlDir();
                }}
                placeholder="~/Downloads"
              />
              <Button variant="primary" size="xs" class="cfg-btn" onClick={persistDlDir}>
                Save
              </Button>
            </div>
          </Popover>
        </div>

        {showMkdir && (
          <div class="inline-upload-bar">
            <input
              class="input xs grow"
              placeholder="New folder name (e.g. checkpoints)"
              value={mkdirName}
              onInput={(e) => setMkdirName((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void doMkdir();
                if (e.key === "Escape") setShowMkdir(false);
              }}
            />
            <Button variant="primary" size="xs" class="cfg-btn" disabled={creatingDir} onClick={() => void doMkdir()}>
              {creatingDir ? "…" : "Create"}
            </Button>
            <button
              type="button"
              class="icon-act-btn"
              onClick={() => setShowMkdir(false)}
              aria-label="Cancel new folder"
            >
              <CloseIcon size={12} />
            </button>
          </div>
        )}

        {showUpload && (
          <div class="inline-upload-bar">
            <input
              class="input xs grow"
              placeholder="Local path (e.g. ~/data/train.py)"
              value={uploadLocal}
              onInput={(e) => setUploadLocal((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void doUpload();
                if (e.key === "Escape") setShowUpload(false);
              }}
            />
            <Button variant="primary" size="xs" class="cfg-btn" disabled={uploading} onClick={() => void doUpload()}>
              {uploading ? "…" : "Send"}
            </Button>
            <button
              type="button"
              class="icon-act-btn"
              onClick={() => setShowUpload(false)}
              aria-label="Cancel upload"
            >
              <CloseIcon size={12} />
            </button>
          </div>
        )}
      </div>

      {preview && (
        <div class="file-preview-pane">
          <div class="file-preview-head">
            <span class="file-preview-title" title={`/${preview.path}`}>
              <FileIcon size={13} />
              <span class="file-preview-name">{preview.name}</span>
              {preview.size != null && <span class="code-tag tone-muted">{fmtSize(preview.size)}</span>}
              {preview.truncated && <span class="ui-badge tone-warn">64 KiB cap</span>}
            </span>
            <span class="row-gap">
              {preview.content !== null && (
                <button
                  type="button"
                  class="icon-act-btn"
                  title="Copy file text"
                  aria-label="Copy file text"
                  onClick={() =>
                    void copyText(preview.content || "").then((ok) =>
                      showToast(ok ? "Copied preview." : "Copy failed."),
                    )
                  }
                >
                  <CopyIcon size={12} />
                </button>
              )}
              <button
                type="button"
                class="icon-act-btn"
                title={`Download ${preview.name}`}
                aria-label={`Download ${preview.name}`}
                onClick={() => void download(preview.path, false)}
              >
                <DownloadIcon size={12} />
              </button>
              <button
                type="button"
                class="icon-act-btn"
                title="Close preview"
                aria-label="Close preview"
                onClick={() => setPreview(null)}
              >
                <CloseIcon size={12} />
              </button>
            </span>
          </div>
          <div class="file-preview-body">
            {preview.loading ? (
              <div class="muted-note">Loading preview…</div>
            ) : preview.error ? (
              <div class="muted-note err-text">{preview.error}</div>
            ) : shouldHighlightFile(preview.name) ? (
              <pre
                class="file-preview-code"
                dangerouslySetInnerHTML={{ __html: highlightCode(preview.content || "") }}
              />
            ) : (
              <pre class="file-preview-code">{preview.content}</pre>
            )}
          </div>
        </div>
      )}

      <div class="files-scroll">
        {error && <div class="alert-banner err">{error}</div>}
        {loading && items.length === 0 && <div class="muted-note">Loading remote files…</div>}
        {visibleItems.length === 0 && !loading && !error && (
          <div class="empty-card">{q ? "No files match filter." : "Directory is empty."}</div>
        )}
        <div class="files-list">
          {visibleItems.map((item) => {
            const isDir = item.type === "directory";
            const isNb = !isDir && item.name.toLowerCase().endsWith(".ipynb");
            const canPrev = !isDir && !isNb && isPreviewableFile(item.name);
            const isActivePrev = preview?.path === item.path;
            return (
              <div key={item.path} class={`file-row${isActivePrev ? " is-previewed" : ""}`}>
                {isDir || isNb || canPrev ? (
                  <button
                    class="file-main"
                    onClick={() =>
                      isDir
                        ? void loadFiles(sessionName, item.path)
                        : isNb
                          ? openRemoteNb(item.path)
                          : void openPreview(item.name, item.path)
                    }
                    title={isNb ? "Open in Notebook tab" : canPrev ? `Preview ${item.name}` : item.path}
                  >
                    {isDir ? <FolderIcon size={14} /> : isNb ? <NotebookIcon size={14} /> : <FileIcon size={14} />}
                    <span class="file-name">{item.name}</span>
                    <span class="file-size">{isDir ? "dir" : fmtSize(item.size)}</span>
                  </button>
                ) : (
                  <div class="file-main" title={item.path}>
                    <FileIcon size={14} />
                    <span class="file-name">{item.name}</span>
                    <span class="file-size">{fmtSize(item.size)}</span>
                  </div>
                )}
                <div class="file-acts">
                  {isNb && (
                    <Button variant="ghost" size="xs" class="nb-save-btn" onClick={() => openRemoteNb(item.path)}>
                      Open
                    </Button>
                  )}
                  <button
                    type="button"
                    class="file-dl-btn"
                    onClick={() => void download(item.path, isDir)}
                    title={isDir ? `Download tar.gz to ${savedDlDir}` : `Download to ${savedDlDir}`}
                    aria-label={`Download ${item.name}`}
                  >
                    <DownloadIcon size={12} />
                    {isDir && <span>tgz</span>}
                  </button>
                  {confirmRm === item.path ? (
                    <InlineConfirm
                      label="Delete"
                      cancelLabel="Cancel delete"
                      onConfirm={() => void remove(item.path)}
                      onCancel={() => setConfirmRm(null)}
                    />
                  ) : (
                    <button
                      type="button"
                      class="icon-act-btn icon-act-del"
                      onClick={() => setConfirmRm(item.path)}
                      title={`Delete ${item.name}`}
                      aria-label={`Delete ${item.name}`}
                    >
                      <CloseIcon size={12} />
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
