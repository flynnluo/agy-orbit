import { Button } from "@agy-orbit/ui";
import { useState } from "preact/hooks";
import { fmtSize, parentPath } from "../format";
import { FileIcon, FolderIcon, NotebookIcon, RefreshIcon } from "../icons";
import {
  activeSessionSig,
  callUiAction,
  filesErrorSig,
  filesItemsSig,
  filesLoadingSig,
  filesPathSig,
  loadFiles,
  openNotebook,
  showToast,
} from "../state";

export function FilesPanel() {
  const sessionName = activeSessionSig.value;
  const path = filesPathSig.value;
  const items = filesItemsSig.value;
  const loading = filesLoadingSig.value;
  const error = filesErrorSig.value;
  const [confirmRm, setConfirmRm] = useState<string | null>(null);
  const [dlTarget, setDlTarget] = useState<string>("~/Downloads");

  if (!sessionName) {
    return <div class="empty-card">Select or allocate a Colab session to browse remote files.</div>;
  }

  const download = async (remotePath: string, isDir: boolean) => {
    const base = remotePath.split("/").filter(Boolean).pop() || "artifact";
    const localPath = `${dlTarget.replace(/\/$/, "")}/${isDir ? `${base}.tar.gz` : base}`;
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
      await loadFiles(path);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div class="panel-body">
      <div class="panel-toolbar">
        <Button variant="ghost" size="xs" onClick={() => void loadFiles("content")}>/content</Button>
        <Button variant="ghost" size="xs" onClick={() => void loadFiles("content/drive/MyDrive")}>Drive</Button>
        <Button variant="ghost" size="xs" onClick={() => void loadFiles(parentPath(path))} title="Parent folder">↑ Up</Button>
        <span class="grow" />
        <Button
          variant="ghost"
          iconOnly
          size="xs"
          aria-busy={loading}
          onClick={() => {
            if (!loading) void loadFiles(path);
          }}
          title="Refresh directory"
          aria-label="Refresh directory"
        >
          <RefreshIcon size={12} class={loading ? "orbit-spin-smooth" : undefined} />
        </Button>
      </div>

      <div class="path-row" title={`/${path}`}>
        <FolderIcon size={13} />
        <code>/{path}</code>
      </div>

      <div class="dl-row">
        <span>Save to</span>
        <input
          class="input xs dl-dir"
          value={dlTarget}
          onInput={(e) => setDlTarget((e.target as HTMLInputElement).value)}
          placeholder="Local download dir"
          title="Destination folder for downloads"
        />
      </div>

      {error && <div class="alert-banner err">{error}</div>}
      {loading && <div class="muted-note">Loading…</div>}

      <div class="files-list">
        {items.length === 0 && !loading && <div class="empty-card">Directory is empty.</div>}
        {items.map((item) => {
          const isDir = item.type === "directory";
          const isNb = !isDir && item.name.toLowerCase().endsWith(".ipynb");
          return (
            <div key={item.path} class="file-row">
              <button
                class="file-main"
                onClick={() => (isDir ? void loadFiles(item.path) : isNb ? void openNotebook(sessionName, "remote", item.path) : undefined)}
                title={isNb ? "Open in Notebook editor" : item.path}
              >
                {isDir ? <FolderIcon size={14} /> : isNb ? <NotebookIcon size={14} /> : <FileIcon size={14} />}
                <span class="file-name">{item.name}</span>
                <span class="file-size">{isDir ? "dir" : fmtSize(item.size)}</span>
              </button>
              <div class="file-acts">
                {isNb && (
                  <Button variant="ghost" size="xs" onClick={() => void openNotebook(sessionName, "remote", item.path)}>
                    Open
                  </Button>
                )}
                <Button variant="ghost" size="xs" onClick={() => void download(item.path, isDir)} title={isDir ? "Download tar.gz" : "Download"}>
                  ↓{isDir ? "tgz" : ""}
                </Button>
                {confirmRm === item.path ? (
                  <Button variant="danger" size="xs" onClick={() => void remove(item.path)}>Del</Button>
                ) : (
                  <Button variant="ghost" size="xs" tone="danger" onClick={() => setConfirmRm(item.path)} aria-label={`Delete ${item.name}`}>✕</Button>
                )}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
