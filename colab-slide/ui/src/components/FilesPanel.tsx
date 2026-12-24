import { Button } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { fmtSize, parentPath } from "../format";
import { ArrowDownIcon, ArrowUpIcon, CloseIcon, FileIcon, FolderIcon, NotebookIcon, RefreshIcon } from "../icons";
import {
  callUiAction,
  filesBySessionSig,
  loadFiles,
  openNotebook,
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
  const [confirmRm, setConfirmRm] = useState<string | null>(null);
  const [dlTarget, setDlTarget] = useState<string>("~/Downloads");

  useEffect(() => {
    if (!loaded && !loading) {
      void loadFiles(sessionName, path || "content");
    }
  }, [sessionName, loaded, loading, path]);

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

  return (
    <div class="files-embedded">
      <div class="files-controls">
        <div class="panel-toolbar">
          <Button variant="subtle" size="xs" onClick={() => void loadFiles(sessionName, "content")}>/content</Button>
          <Button variant="subtle" size="xs" onClick={() => void loadFiles(sessionName, "content/drive/MyDrive")} title="Browse Google Drive (mount Drive first if empty)">Drive</Button>
          <Button variant="subtle" size="xs" class="card-head-btn" onClick={() => void loadFiles(sessionName, parentPath(path))} title="Parent folder">
            <ArrowUpIcon size={11} />
            <span>Up</span>
          </Button>
          <span class="grow" />
          <Button
            variant="subtle"
            iconOnly
            size="xs"
            aria-busy={loading}
            onClick={() => {
              if (!loading) void loadFiles(sessionName, path);
            }}
            title="Refresh directory"
            aria-label="Refresh directory"
          >
            <RefreshIcon size={12} class={loading ? "orbit-spin-smooth" : undefined} />
          </Button>
        </div>

        <div class="files-meta-row">
          <div class="path-row grow" title={`/${path}`}>
            <FolderIcon size={13} />
            <code>/{path}</code>
          </div>
          <label class="dl-row" title="Destination folder for downloads">
            <span>To</span>
            <input
              class="input xs dl-dir"
              value={dlTarget}
              onInput={(e) => setDlTarget((e.target as HTMLInputElement).value)}
              placeholder="~/Downloads"
            />
          </label>
        </div>
      </div>

      <div class="files-scroll">
        {error && <div class="alert-banner err">{error}</div>}
        {loading && items.length === 0 && <div class="muted-note">Loading remote files…</div>}
        {items.length === 0 && !loading && !error && <div class="empty-card">Directory is empty.</div>}
        <div class="files-list">
          {items.map((item) => {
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
                    <Button variant="ghost" size="xs" onClick={() => openRemoteNb(item.path)}>
                      Open
                    </Button>
                  )}
                  <Button variant="ghost" size="xs" class="cap-act-btn" onClick={() => void download(item.path, isDir)} title={isDir ? "Download tar.gz" : "Download"}>
                    <ArrowDownIcon size={11} />
                    <span>{isDir ? "tgz" : ""}</span>
                  </Button>
                  {confirmRm === item.path ? (
                    <span class="confirm-inline">
                      <Button variant="danger" size="xs" onClick={() => void remove(item.path)}>Del</Button>
                      <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => setConfirmRm(null)} aria-label="Cancel delete">
                        <CloseIcon size={11} />
                      </Button>
                    </span>
                  ) : (
                    <Button variant="ghost" iconOnly size="xs" tone="danger" class="cell-icon-btn" onClick={() => setConfirmRm(item.path)} aria-label={`Delete ${item.name}`}>
                      <CloseIcon size={12} />
                    </Button>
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
