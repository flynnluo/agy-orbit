import { render } from "preact";
import { useState } from "preact/hooks";
import {
  Badge,
  Button,
  CustomSelect,
  Popover,
  SegmentedTabs,
  Skeleton,
  ToastStack,
  TopBar,
  applyDocumentTheme,
  pushToast,
} from "../src/index";

type Accent = "pi" | "pulse" | "colab";
type Tab = "surfaces" | "motion" | "tokens";

function ShowcaseApp() {
  const [theme, setTheme] = useState<"dark" | "light">("dark");
  const [accent, setAccent] = useState<Accent>("pi");
  const [tab, setTab] = useState<Tab>("surfaces");
  const [popoverOpen, setPopoverOpen] = useState(false);
  const [model, setModel] = useState("gemini-neon");

  const toggleTheme = () => {
    const next = theme === "dark" ? "light" : "dark";
    setTheme(next);
    applyDocumentTheme(next);
  };

  const changeAccent = (next: Accent) => {
    setAccent(next);
    document.documentElement.setAttribute("data-accent", next);
  };

  return (
    <div
      class="orbit-ambient"
      style={{
        display: "flex",
        flexDirection: "column",
        height: "100%",
      }}
    >
      <TopBar
        title="orbit-ui"
        subtitle="v0.0.0"
        leading={<Badge tone="accent" live>Live</Badge>}
        trailing={
          <Button variant="ghost" size="sm" onClick={toggleTheme}>
            {theme === "dark" ? "Light" : "Dark"}
          </Button>
        }
      />

      <main class="orbit-scroll orbit-grow" style={{ padding: "14px", display: "flex", flexDirection: "column", gap: "12px" }}>
        <div class="orbit-row-between" style={{ flexWrap: "wrap" }}>
          <SegmentedTabs
            value={tab}
            onChange={setTab}
            options={[
              { value: "surfaces", label: "Glass" },
              { value: "motion", label: "Motion" },
              { value: "tokens", label: "Tokens" },
            ]}
          />
          <SegmentedTabs
            value={accent}
            onChange={changeAccent}
            ariaLabel="Plugin accent"
            options={[
              { value: "pi", label: "Pi" },
              { value: "pulse", label: "Pulse" },
              { value: "colab", label: "Colab" },
            ]}
          />
        </div>

        <section class="orbit-card" style={{ padding: "12px", display: "flex", flexDirection: "column", gap: "10px" }}>
          <div class="orbit-row-between">
            <span style={{ fontWeight: 600 }}>Active Controls ({tab})</span>
            <span class="orbit-tabular orbit-muted" style={{ fontSize: "11px" }}>120-220ms · GPU</span>
          </div>
          <div class="orbit-row" style={{ flexWrap: "wrap" }}>
            <CustomSelect
              value={model}
              onChange={(v) => {
                setModel(v);
                pushToast(`Switched preset to ${v}`, "ok");
              }}
              options={[
                { value: "gemini-neon", label: "Gemini Neon" },
                { value: "gemini-carbon", label: "Gemini Carbon" },
                { value: "pi-rpc", label: "Pi RPC" },
              ]}
            />
            <Popover
              open={popoverOpen}
              onOpenChange={setPopoverOpen}
              trigger={
                <Button variant="subtle" onClick={() => setPopoverOpen((v) => !v)}>
                  Glass Popover
                </Button>
              }
            >
              <div class="orbit-stack" style={{ gap: "6px" }}>
                <div style={{ fontWeight: 600, fontSize: "12px" }}>Frosted Inspector</div>
                <div class="orbit-muted" style={{ fontSize: "11.5px" }}>
                  18px blur, 150% saturation, and 1px inner top highlight calibrated for light &amp; dark surfaces.
                </div>
                <div class="orbit-row-between">
                  <Badge tone="ok">60 fps</Badge>
                  <Button variant="primary" size="sm" onClick={() => setPopoverOpen(false)}>
                    Done
                  </Button>
                </div>
              </div>
            </Popover>
            <Button variant="primary" onClick={() => pushToast("Action saved to plugin state", "info")}>
              Notify
            </Button>
            <Button variant="danger" onClick={() => pushToast("Simulated warning toast", "warn")}>
              Warn
            </Button>
          </div>
        </section>

        <section class="orbit-card" style={{ padding: "12px" }}>
          <div class="orbit-stack">
            <div style={{ fontWeight: 600 }}>Loading Shimmer</div>
            <Skeleton height="10px" width="76%" />
            <Skeleton height="10px" width="52%" />
          </div>
        </section>

        {Array.from({ length: 8 }).map((_, i) => (
          <section key={i} class="orbit-card" style={{ padding: "10px 12px" }}>
            <div class="orbit-row-between">
              <span style={{ fontWeight: 500 }}>Scroll layer row #{i + 1}</span>
              <span class="orbit-tabular orbit-muted" style={{ fontSize: "11px" }}>
                {(12.4 + i * 3.1).toFixed(1)} ms
              </span>
            </div>
            <div class="orbit-muted" style={{ fontSize: "11.5px", marginTop: "3px" }}>
              Scroll under the sticky TopBar to inspect blur(14px) glass translucency.
            </div>
          </section>
        ))}
      </main>

      <ToastStack />
    </div>
  );
}

const root = document.getElementById("root");
if (root) {
  render(<ShowcaseApp />, root);
}
