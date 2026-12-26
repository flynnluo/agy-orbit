import { Button, Popover } from "../kit";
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
  RefreshIcon,
  UploadIcon,
} from "../icons";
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

  const remove = async (remotePath: string) => {
    try {
      await callUiAction("files_op", { sessionName, fileAction: "rm", remotePath });
      setConfirmRm(null);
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
            <RefreshIcon size={14} class={loading ? "orbit-spin-smooth" : undefined} />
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
            variant={showUpload ? "primary" : "subtle"}
            size="xs"
            class="files-nav-btn"
            onClick={() => setShowUpload(!showUpload)}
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
            return (
              <div key={item.path} class="file-row">
                {isDir || isNb ? (
                  <button
                    class="file-main"
                    onClick={() => (isDir ? void loadFiles(sessionName, item.path) : openRemoteNb(item.path))}
                    title={isNb ? "Open in Notebook tab" : item.path}
                  >
                    {isDir ? <FolderIcon size={14} /> : <NotebookIcon size={14} />}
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
                    <span class="confirm-inline">
                      <Button variant="danger" size="xs" class="nb-save-btn" onClick={() => void remove(item.path)}>Del</Button>
                      <button
                        type="button"
                        class="icon-act-btn"
                        onClick={() => setConfirmRm(null)}
                        aria-label="Cancel delete"
                      >
                        <CloseIcon size={12} />
                      </button>
                    </span>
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
