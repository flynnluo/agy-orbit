import type { AgentSlug } from "./types";

export type ProviderBrand =
  | "openai"
  | "gemini"
  | "claude"
  | "deepseek"
  | "qwen"
  | "kimi"
  | "grok"
  | "meta"
  | "xiaomi"
  | "glm"
  | "minimax"
  | "mistral"
  | "other";

export function inferProviderBrand(model: string): ProviderBrand {
  const m = model.toLowerCase();
  if (m.includes("gemini") || m.includes("gemma") || m.includes("imagen")) return "gemini";
  if (m.includes("claude") || m.includes("sonnet") || m.includes("opus") || m.includes("haiku")) return "claude";
  if (
    m.includes("gpt") ||
    m.includes("openai") ||
    m.includes("codex") ||
    m.includes("chatgpt") ||
    /(^|[/:-])o[134]($|[-._])/.test(m)
  ) {
    return "openai";
  }
  if (m.includes("deepseek")) return "deepseek";
  if (m.includes("qwen") || m.includes("qwq")) return "qwen";
  if (m.includes("kimi") || m.includes("moonshot")) return "kimi";
  if (m.includes("grok")) return "grok";
  if (m.includes("llama") || m.includes("meta")) return "meta";
  if (m.includes("mimo") || m.includes("xiaomi")) return "xiaomi";
  if (m.includes("glm") || m.includes("zhipu")) return "glm";
  if (m.includes("minimax") || m.includes("abab")) return "minimax";
  if (m.includes("mistral") || m.includes("mixtral") || m.includes("codestral") || m.includes("devstral")) {
    return "mistral";
  }
  return "other";
}

const AGY_ARCH_D =
  "M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z";
const GEM_STAR_D =
  "M12 1.2C12.5 7.4 16.6 11.5 22.8 12C16.6 12.5 12.5 16.6 12 22.8C11.5 16.6 7.4 12.5 1.2 12C7.4 11.5 11.5 7.4 12 1.2Z";

export function SharedSvgDefs() {
  return (
    <svg class="ap-svg-defs" aria-hidden="true">
      <defs>
        <clipPath id="ap-agy-c">
          <path d={AGY_ARCH_D} />
        </clipPath>
        <radialGradient id="ap-agy-g" cx="0.5" cy="0.5" r="0.5">
          <stop offset="0%" stop-color="#00B95C" />
          <stop offset="100%" stop-color="#00B95C" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-y" cx="0.5" cy="0.5" r="0.5">
          <stop offset="0%" stop-color="#FFE432" />
          <stop offset="45%" stop-color="#FBBC04" stop-opacity="0.85" />
          <stop offset="100%" stop-color="#FBBC04" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-r" cx="0.5" cy="0.5" r="0.5">
          <stop offset="0%" stop-color="#FC413D" />
          <stop offset="100%" stop-color="#FC413D" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-b" cx="0.5" cy="0.5" r="0.5">
          <stop offset="0%" stop-color="#749BFF" />
          <stop offset="100%" stop-color="#749BFF" stop-opacity="0" />
        </radialGradient>

        <clipPath id="ap-gem-c">
          <path d={GEM_STAR_D} />
        </clipPath>
        <radialGradient id="ap-gem-t" cx="12" cy="1.8" r="11.5" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#EA4335" />
          <stop offset="52%" stop-color="#EA4335" stop-opacity="0.88" />
          <stop offset="100%" stop-color="#EA4335" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-gem-l" cx="1.8" cy="12" r="12" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#FBBC05" />
          <stop offset="50%" stop-color="#FBBC05" stop-opacity="0.92" />
          <stop offset="100%" stop-color="#FBBC05" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-gem-b" cx="12" cy="22.2" r="11.5" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#34A853" />
          <stop offset="50%" stop-color="#34A853" stop-opacity="0.9" />
          <stop offset="100%" stop-color="#34A853" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-gem-r" cx="22.2" cy="12" r="11.5" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#4285F4" />
          <stop offset="58%" stop-color="#4285F4" stop-opacity="0.9" />
          <stop offset="100%" stop-color="#4285F4" stop-opacity="0" />
        </radialGradient>

        <linearGradient id="ap-oai-g" x1="2" y1="2" x2="22" y2="22" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#34D399" />
          <stop offset="100%" stop-color="#10A37F" />
        </linearGradient>
        <linearGradient id="ap-cld-g" x1="2" y1="2" x2="22" y2="22" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#F29B74" />
          <stop offset="100%" stop-color="#D97757" />
        </linearGradient>
        <linearGradient id="ap-ds-g" x1="1" y1="4" x2="23" y2="20" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#6E8BFF" />
          <stop offset="100%" stop-color="#3B5BFF" />
        </linearGradient>
        <linearGradient id="ap-qwn-g" x1="2" y1="2" x2="22" y2="22" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#8B5CF6" />
          <stop offset="100%" stop-color="#3B5BFF" />
        </linearGradient>
        <linearGradient id="ap-mta-a" x1="0" y1="4" x2="24" y2="20" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#0082FB" />
          <stop offset="100%" stop-color="#0064E0" />
        </linearGradient>
        <linearGradient id="ap-mta-b" x1="12" y1="4" x2="24" y2="18" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#007CF6" />
          <stop offset="100%" stop-color="#0082FB" />
        </linearGradient>
        <linearGradient id="ap-mi-g" x1="1" y1="6" x2="23" y2="18" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#FF8A2B" />
          <stop offset="100%" stop-color="#FF5500" />
        </linearGradient>
        <linearGradient id="ap-glm-g" x1="0" y1="2" x2="24" y2="22" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#38BDF8" />
          <stop offset="100%" stop-color="#3859FF" />
        </linearGradient>
        <linearGradient id="ap-mm-g" x1="0" y1="12" x2="24" y2="12" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#E2167E" />
          <stop offset="100%" stop-color="#FE603C" />
        </linearGradient>
      </defs>
    </svg>
  );
}

/** Mini 4-bar Agent Pulse brand equalizer matching logo.svg palette. */
export function PulseBars({ state }: { state: "live" | "syncing" | "paused" }) {
  return (
    <span class={`ap-pulse-bars is-${state}`} aria-hidden="true">
      <i />
      <i />
      <i />
      <i />
    </span>
  );
}

export function AgentIcon({ slug, size = 15 }: { slug: AgentSlug; size?: number }) {
  if (slug === "pi") {
    return (
      <svg width={size} height={size} viewBox="125 125 550 550" fill="none" aria-hidden="true">
        <path fill="#F09082" d="M165.29 165.29H517.36V400H400V282.65H165.29Z" />
        <path fill="#4D9ABF" d="M165.29 282.65H282.65V400H400V517.36H282.65V634.72H165.29Z" />
        <path fill="#F1BE58" d="M517.36 400H634.72V634.72H517.36Z" />
      </svg>
    );
  }
  if (slug === "agy") {
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path d={AGY_ARCH_D} fill="#3186FF" />
        <g clip-path="url(#ap-agy-c)">
          <circle cx="3" cy="10" r="10" fill="url(#ap-agy-g)" />
          <circle cx="9" cy="3" r="9.5" fill="url(#ap-agy-y)" />
          <circle cx="19" cy="6" r="10" fill="url(#ap-agy-r)" />
          <circle cx="21" cy="14" r="7.5" fill="url(#ap-agy-b)" />
        </g>
      </svg>
    );
  }
  if (slug === "codex") {
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path d="M12 2.5l8 4.6v9.8l-8 4.6-8-4.6V7.1l8-4.6z" stroke="#a78bfa" stroke-width="2" stroke-linejoin="round" />
        <path d="M8.8 10l2.6 2-2.6 2M12.6 14h2.8" stroke="#c4b5fd" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    );
  }
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect x="4" y="4" width="16" height="16" rx="2" stroke="currentColor" stroke-width="2.2" />
      <rect x="9.2" y="9.2" width="5.6" height="5.6" rx="0.8" fill="currentColor" opacity="0.48" />
    </svg>
  );
}

/* Official Lossless Frameless True-Color Brand Icons (1:1 Pi Slice / Lobe Icons fidelity) */
export function ModelBrandIcon({ model, size = 14 }: { model: string; size?: number }) {
  const brand = inferProviderBrand(model);
  return (
    <span class="brand-icon" data-brand={brand} aria-hidden="true">
      <svg viewBox="0 0 24 24" width={size} height={size} fill="none" shape-rendering="geometricPrecision">
        {brand === "gemini" && (
          <g clip-path="url(#ap-gem-c)">
            <rect width="24" height="24" fill="#3B82F6" />
            <rect width="24" height="14" fill="url(#ap-gem-t)" />
            <rect y="2" width="14" height="20" fill="url(#ap-gem-l)" />
            <rect y="10" width="24" height="14" fill="url(#ap-gem-b)" />
            <rect x="10" y="2" width="14" height="20" fill="url(#ap-gem-r)" />
          </g>
        )}
        {brand === "openai" && (
          <g transform="translate(12 12) scale(0.91) translate(-12 -11.89)">
            <path
              fill="url(#ap-oai-g)"
              fill-rule="evenodd"
              d="M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z"
            />
          </g>
        )}
        {brand === "claude" && (
          <g transform="translate(12 12) scale(0.86) translate(-12 -12)">
            <path
              fill="url(#ap-cld-g)"
              d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z"
            />
          </g>
        )}
        {brand === "deepseek" && (
          <g transform="translate(12 12) scale(0.95) translate(-12 -11.83)">
            <path
              fill="url(#ap-ds-g)"
              d="M23.748 4.482c-.254-.124-.364.113-.512.234-.051.039-.094.09-.137.136-.372.397-.806.657-1.373.626-.829-.046-1.537.214-2.163.848-.133-.782-.575-1.248-1.247-1.548-.352-.156-.708-.311-.955-.65-.172-.241-.219-.51-.305-.774-.055-.16-.11-.323-.293-.35-.2-.031-.278.136-.356.276-.313.572-.434 1.202-.422 1.84.027 1.436.633 2.58 1.838 3.393.137.093.172.187.129.323-.082.28-.18.552-.266.833-.055.179-.137.217-.329.14a5.526 5.526 0 01-1.736-1.18c-.857-.828-1.631-1.742-2.597-2.458a11.365 11.365 0 00-.689-.471c-.985-.957.13-1.743.388-1.836.27-.098.093-.432-.779-.428-.872.004-1.67.295-2.687.684a3.055 3.055 0 01-.465.137 9.597 9.597 0 00-2.883-.102c-1.885.21-3.39 1.102-4.497 2.623C.082 8.606-.231 10.684.152 12.85c.403 2.284 1.569 4.175 3.36 5.653 1.858 1.533 3.997 2.284 6.438 2.14 1.482-.085 3.133-.284 4.994-1.86.47.234.962.327 1.78.397.63.059 1.236-.03 1.705-.128.735-.156.684-.837.419-.961-2.155-1.004-1.682-.595-2.113-.926 1.096-1.296 2.746-2.642 3.392-7.003.05-.347.007-.565 0-.845-.004-.17.035-.237.23-.256a4.173 4.173 0 001.545-.475c1.396-.763 1.96-2.015 2.093-3.517.02-.23-.004-.467-.247-.588zM11.581 18c-2.089-1.642-3.102-2.183-3.52-2.16-.392.024-.321.471-.235.763.09.288.207.486.371.739.114.167.192.416-.113.603-.673.416-1.842-.14-1.897-.167-1.361-.802-2.5-1.86-3.301-3.307-.774-1.393-1.224-2.887-1.298-4.482-.02-.386.093-.522.477-.592a4.696 4.696 0 011.529-.039c2.132.312 3.946 1.265 5.468 2.774.868.86 1.525 1.887 2.202 2.891.72 1.066 1.494 2.082 2.48 2.914.348.292.625.514.891.677-.802.09-2.14.11-3.054-.614zm1-6.44a.306.306 0 01.415-.287.302.302 0 01.2.288.306.306 0 01-.31.307.303.303 0 01-.304-.308zm3.11 1.596c-.2.081-.399.151-.59.16a1.245 1.245 0 01-.798-.254c-.274-.23-.47-.358-.552-.758a1.73 1.73 0 01.016-.588c.07-.327-.008-.537-.239-.727-.187-.156-.426-.199-.688-.199a.559.559 0 01-.254-.078c-.11-.054-.2-.19-.114-.358.028-.054.16-.186.192-.21.356-.202.767-.136 1.146.016.352.144.618.408 1.001.782.391.451.462.576.685.914.176.265.336.537.445.848.067.195-.019.354-.25.452z"
            />
          </g>
        )}
        {brand === "qwen" && (
          <g transform="translate(12 12) scale(0.86) translate(-11.8 -12)">
            <path
              fill="url(#ap-qwn-g)"
              d="M19.713 2.825h-5.907c0-.251-.066-.503-.196-.728L12.819.728A1.46 1.46 0 0 0 11.559 0h-1.58c-.52 0-1 .275-1.26.728l-2.42 4.19a1.45 1.45 0 0 0 0 1.453l.791 1.37c.26.448.74.727 1.26.727h11.36c.52 0 1-.275 1.26-.728l.79-1.37a1.45 1.45 0 0 0 0-1.451l-.79-1.37a1.46 1.46 0 0 0-1.26-.728zM.195 9.905l2.951 5.115a1.46 1.46 0 0 0-.531.531l-.791 1.37a1.45 1.45 0 0 0 0 1.452l.79 1.37c.26.448.74.727 1.26.727h4.84c.52 0 1-.275 1.26-.728l.79-1.37a1.45 1.45 0 0 0 0-1.451L5.086 7.083a1.46 1.46 0 0 0-1.26-.728h-1.58c-.52 0-1 .276-1.26.728l-.79 1.37a1.45 1.45 0 0 0 0 1.452m15.888 13.367 2.951-5.115c.217.125.469.196.728.196h1.582c.52 0 1-.275 1.26-.728l.79-1.37a1.45 1.45 0 0 0 0-1.451l-2.42-4.191a1.46 1.46 0 0 0-1.259-.728h-1.582c-.52 0-1 .276-1.259.728l-5.678 9.838a1.45 1.45 0 0 0 0 1.452l.79 1.37c.26.448.74.727 1.26.727h1.582c.52 0 1-.275 1.26-.728z"
            />
          </g>
        )}
        {brand === "kimi" && (
          <g transform="translate(12 12) scale(0.98) translate(-13.38 -10)">
            <path d="M21.846 0a1.923 1.923 0 110 3.846H20.15a.226.226 0 01-.227-.226V1.923C19.923.861 20.784 0 21.846 0z" fill="#1783FF" />
            <path
              fill="currentColor"
              d="M11.065 11.199l7.257-7.2c.137-.136.06-.41-.116-.41H14.3a.164.164 0 00-.117.051l-7.82 7.756c-.122.12-.302.013-.302-.179V3.82c0-.127-.083-.23-.185-.23H3.186c-.103 0-.186.103-.186.23V19.77c0 .128.083.23.186.23h2.69c.103 0 .186-.102.186-.23v-3.25c0-.069.025-.135.069-.178l2.424-2.406a.158.158 0 01.205-.023l6.484 4.772a7.677 7.677 0 003.453 1.283c.108.012.2-.095.2-.23v-3.06c0-.117-.07-.212-.164-.227a5.028 5.028 0 01-2.027-.807l-5.613-4.064c-.117-.078-.132-.279-.028-.381z"
            />
          </g>
        )}
        {brand === "grok" && (
          <g transform="translate(12 12) scale(0.90) translate(-12 -12.02)" fill="currentColor" fill-rule="evenodd">
            <path d="M9.27 15.29l7.978-5.897c.391-.29.95-.177 1.137.272.98 2.369.542 5.215-1.41 7.169-1.951 1.954-4.667 2.382-7.149 1.406l-2.711 1.257c3.889 2.661 8.611 2.003 11.562-.953 2.341-2.344 3.066-5.539 2.388-8.42l.006.007c-.983-4.232.242-5.924 2.75-9.383.06-.082.12-.164.179-.248l-3.301 3.305v-.01L9.267 15.292M7.623 16.723c-2.792-2.67-2.31-6.801.071-9.184 1.761-1.763 4.647-2.483 7.166-1.425l2.705-1.25a7.808 7.808 0 00-1.829-1A8.975 8.975 0 005.984 5.83c-2.533 2.536-3.33 6.436-1.962 9.764 1.022 2.487-.653 4.246-2.34 6.022-.599.63-1.199 1.259-1.682 1.925l7.62-6.815" />
          </g>
        )}
        {brand === "meta" && (
          <g transform="translate(12 12) scale(0.96) translate(-12 -12)">
            <path d="M6.897 4h-.024l-.031 2.615h.022c1.715 0 3.046 1.357 5.94 6.246l.175.297.012.02 1.62-2.438-.012-.019a48.763 48.763 0 00-1.098-1.716 28.01 28.01 0 00-1.175-1.629C10.413 4.932 8.812 4 6.896 4z" fill="url(#ap-mta-a)" />
            <path d="M6.873 4C4.95 4.01 3.247 5.258 2.02 7.17a4.352 4.352 0 00-.01.017l2.254 1.231.011-.017c.718-1.083 1.61-1.774 2.568-1.785h.021L6.896 4h-.023z" fill="url(#ap-mta-a)" />
            <path d="M2.019 7.17l-.011.017C1.2 8.447.598 9.995.274 11.664l-.005.022 2.534.6.004-.022c.27-1.467.786-2.828 1.456-3.845l.011-.017L2.02 7.17z" fill="url(#ap-mta-a)" />
            <path d="M2.807 12.264l-2.533-.6-.005.022c-.177.918-.267 1.851-.269 2.786v.023l2.598.233v-.023a12.591 12.591 0 01.21-2.44z" fill="#007CF6" />
            <path d="M2.677 15.537a5.462 5.462 0 01-.079-.813v-.022L0 14.468v.024a8.89 8.89 0 00.146 1.652l2.535-.585a4.106 4.106 0 01-.004-.022z" fill="#007FF9" />
            <path d="M3.27 16.89c-.284-.31-.484-.756-.589-1.328l-.004-.021-2.535.585.004.021c.192 1.01.568 1.85 1.106 2.487l.014.017 2.018-1.745a2.106 2.106 0 01-.015-.016z" fill="#0082FB" />
            <path d="M10.78 9.654c-1.528 2.35-2.454 3.825-2.454 3.825-2.035 3.2-2.739 3.917-3.871 3.917a1.545 1.545 0 01-1.186-.508l-2.017 1.744.014.017C2.01 19.518 3.058 20 4.356 20c1.963 0 3.374-.928 5.884-5.33l1.766-3.13a41.283 41.283 0 00-1.227-1.886z" fill="#0082FB" />
            <path d="M13.502 5.946l-.016.016c-.4.43-.786.908-1.16 1.416.378.483.768 1.024 1.175 1.63.48-.743.928-1.345 1.367-1.807l.016-.016-1.382-1.24z" fill="url(#ap-mta-b)" />
            <path d="M20.918 5.713C19.853 4.633 18.583 4 17.225 4c-1.432 0-2.637.787-3.723 1.944l-.016.016 1.382 1.24.016-.017c.715-.747 1.408-1.12 2.176-1.12.826 0 1.6.39 2.27 1.075l.015.016 1.589-1.425-.016-.016z" fill="#0082FB" />
            <path d="M23.998 14.125c-.06-3.467-1.27-6.566-3.064-8.396l-.016-.016-1.588 1.424.015.016c1.35 1.392 2.277 3.98 2.361 6.971v.023h2.292v-.022z" fill="url(#ap-mta-b)" />
            <path d="M23.998 14.15v-.023h-2.292v.022c.004.14.006.282.006.424 0 .815-.121 1.474-.368 1.95l-.011.022 1.708 1.782.013-.02c.62-.96.946-2.293.946-3.91 0-.083 0-.165-.002-.247z" fill="#0080F9" />
            <path d="M21.344 16.52l-.011.02c-.214.402-.519.67-.917.787l.778 2.462a3.493 3.493 0 00.438-.182 3.558 3.558 0 001.366-1.218l.044-.065.012-.02-1.71-1.784z" fill="#007CF6" />
            <path d="M19.92 17.393c-.262 0-.492-.039-.718-.14l-.798 2.522c.449.153.927.222 1.46.222.492 0 .943-.073 1.352-.215l-.78-2.462c-.167.05-.341.075-.517.073z" fill="#0377EF" />
            <path d="M18.323 16.534l-.014-.017-1.836 1.914.016.017c.637.682 1.246 1.105 1.937 1.337l.797-2.52c-.291-.125-.573-.353-.9-.731z" fill="#0471E9" />
            <path d="M18.309 16.515c-.55-.642-1.232-1.712-2.303-3.44l-1.396-2.336-.011-.02-1.62 2.438.012.02.989 1.668c.959 1.61 1.74 2.774 2.493 3.585l.016.016 1.834-1.914a2.353 2.353 0 01-.014-.017z" fill="url(#ap-mta-a)" />
          </g>
        )}
        {brand === "xiaomi" && (
          <g transform="translate(12 12) scale(1.60) translate(-11.94 -12)" fill="url(#ap-mi-g)">
            <path d="M4.906 7.405h5.624c1.47 0 3.007.068 3.764.827.746.746.827 2.233.83 3.676v4.54a.15.15 0 0 1-.152.147h-1.947a.15.15 0 0 1-.152-.148V11.83c-.002-.806-.048-1.634-.464-2.051-.358-.36-1.026-.441-1.72-.458H7.158a.15.15 0 0 0-.151.147v6.98a.15.15 0 0 1-.152.148H4.906a.15.15 0 0 1-.15-.148V7.554a.15.15 0 0 1 .15-.149z" />
            <path d="M17.037 7.405h1.949a.15.15 0 0 1 .15.15v8.892a.15.15 0 0 1-.15.148h-1.949a.15.15 0 0 1-.151-.148V7.554a.15.15 0 0 1 .151-.149z" />
            <path d="M8.92 10.948h2.046c.083 0 .15.066.15.147v5.352a.15.15 0 0 1-.15.148H8.92a.15.15 0 0 1-.152-.148v-5.352a.15.15 0 0 1 .152-.147Z" />
          </g>
        )}
        {brand === "glm" && (
          <g transform="translate(12 12) scale(0.88) translate(-12 -12)">
            <path
              fill="url(#ap-glm-g)"
              fill-rule="evenodd"
              d="M12.105 2L9.927 4.953H.653L2.83 2h9.276zM23.254 19.048L21.078 22h-9.242l2.174-2.952h9.244zM24 2L9.264 22H0L14.736 2H24z"
            />
          </g>
        )}
        {brand === "minimax" && (
          <g transform="translate(12 12) scale(0.92) translate(-12 -12)">
            <path
              fill="url(#ap-mm-g)"
              d="M16.278 2c1.156 0 2.093.927 2.093 2.07v12.501a.74.74 0 00.744.709.74.74 0 00.743-.709V9.099a2.06 2.06 0 012.071-2.049A2.06 2.06 0 0124 9.1v6.561a.649.649 0 01-.652.645.649.649 0 01-.653-.645V9.1a.762.762 0 00-.766-.758.762.762 0 00-.766.758v7.472a2.037 2.037 0 01-2.048 2.026 2.037 2.037 0 01-2.048-2.026v-12.5a.785.785 0 00-.788-.753.785.785 0 00-.789.752l-.001 15.904A2.037 2.037 0 0113.441 22a2.037 2.037 0 01-2.048-2.026V18.04c0-.356.292-.645.652-.645.36 0 .652.289.652.645v1.934c0 .263.142.506.372.638.23.131.514.131.744 0a.734.734 0 00.372-.638V4.07c0-1.143.937-2.07 2.093-2.07zm-5.674 0c1.156 0 2.093.927 2.093 2.07v11.523a.648.648 0 01-.652.645.648.648 0 01-.652-.645V4.07a.785.785 0 00-.789-.78.785.785 0 00-.789.78v14.013a2.06 2.06 0 01-2.07 2.048 2.06 2.06 0 01-2.071-2.048V9.1a.762.762 0 00-.766-.758.762.762 0 00-.766.758v3.8a2.06 2.06 0 01-2.071 2.049A2.06 2.06 0 010 12.9v-1.378c0-.357.292-.646.652-.646.36 0 .653.29.653.646V12.9c0 .418.343.757.766.757s.766-.339.766-.757V9.099a2.06 2.06 0 012.07-2.048 2.06 2.06 0 012.071 2.048v8.984c0 .419.343.758.767.758.423 0 .766-.339.766-.758V4.07c0-1.143.937-2.07 2.093-2.07z"
            />
          </g>
        )}
        {brand === "mistral" && (
          <g transform="translate(12 12) scale(0.95) translate(-12 -11.97)">
            <path d="M3.428 3.4h3.429v3.428H3.428V3.4zm13.714 0h3.43v3.428h-3.43V3.4z" fill="#FFD800" />
            <path d="M3.428 6.828h6.857v3.429H3.429V6.828zm10.286 0h6.857v3.429h-6.857V6.828z" fill="#FFAF00" />
            <path d="M3.428 10.258h17.144v3.428H3.428v-3.428z" fill="#FF8205" />
            <path d="M3.428 13.686h3.429v3.428H3.428v-3.428zm6.858 0h3.429v3.428h-3.429v-3.428zm6.856 0h3.43v3.428h-3.43v-3.428z" fill="#FA500F" />
            <path d="M0 17.114h10.286v3.429H0v-3.429zm13.714 0H24v3.429H13.714v-3.429z" fill="#E10500" />
          </g>
        )}
        {brand === "other" && (
          <>
            <polygon points="12 3.2 20.2 12 12 20.8 3.8 12" stroke="var(--brand-other)" stroke-width="1.75" stroke-linejoin="round" />
            <circle cx="12" cy="12" r="2.2" fill="var(--brand-other)" />
          </>
        )}
      </svg>
    </span>
  );
}

/* Unified Lucide-Spec Action Icons (24×24, stroke-width 1.75, round caps/joins) */

export type UiIconKind =
  | "refresh"
  | "download"
  | "check"
  | "sliders"
  | "cols"
  | "chevron"
  | "close"
  | "grip"
  | "lock"
  | "copy"
  | "export"
  | "filter"
  | "more"
  | "sortAsc"
  | "sortDesc";

export function UiIcon({
  kind,
  size = 15,
  class: className,
}: {
  kind: UiIconKind;
  size?: number;
  class?: string;
}) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
      class={className}
      aria-hidden="true"
    >
      {kind === "refresh" && (
        <>
          <path d="M21 12a9 9 0 1 1-2.64-6.36" />
          <polyline points="21 3 21 9 15 9" />
        </>
      )}
      {kind === "check" && <polyline points="4 12.5 9.5 18 20 6.5" />}
      {kind === "download" && (
        <>
          <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
          <polyline points="7 10 12 15 17 10" />
          <line x1="12" y1="15" x2="12" y2="3" />
        </>
      )}
      {kind === "sliders" && (
        <>
          <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
          <circle cx="16" cy="6" r="2" />
          <circle cx="10" cy="12" r="2" />
          <circle cx="18" cy="18" r="2" />
        </>
      )}
      {kind === "cols" && (
        <>
          <rect x="3" y="4" width="18" height="16" rx="2" />
          <path d="M9 4v16M15 4v16" />
        </>
      )}
      {kind === "chevron" && <polyline points="9 6 15 12 9 18" />}
      {kind === "close" && <path d="M18 6L6 18M6 6l12 12" />}
      {kind === "grip" && (
        <g fill="currentColor" stroke="none">
          <circle cx="9" cy="6" r="1.5" />
          <circle cx="15" cy="6" r="1.5" />
          <circle cx="9" cy="12" r="1.5" />
          <circle cx="15" cy="12" r="1.5" />
          <circle cx="9" cy="18" r="1.5" />
          <circle cx="15" cy="18" r="1.5" />
        </g>
      )}
      {kind === "lock" && (
        <>
          <rect x="5" y="11" width="14" height="10" rx="2" />
          <path d="M8 11V7a4 4 0 0 1 8 0v4" />
        </>
      )}
      {kind === "copy" && (
        <>
          <rect x="9" y="9" width="11" height="11" rx="2" />
          <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
        </>
      )}
      {kind === "export" && (
        <>
          <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
          <polyline points="14 2 14 8 20 8" />
          <line x1="8" y1="13" x2="16" y2="13" />
          <line x1="8" y1="17" x2="13" y2="17" />
        </>
      )}
      {kind === "filter" && <polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3" />}
      {kind === "more" && (
        <g fill="currentColor" stroke="none">
          <circle cx="5.5" cy="12" r="1.65" />
          <circle cx="12" cy="12" r="1.65" />
          <circle cx="18.5" cy="12" r="1.65" />
        </g>
      )}
      {kind === "sortAsc" && <path d="M12 19V5M6 11l6-6 6 6" />}
      {kind === "sortDesc" && <path d="M12 5v14M6 13l6 6 6-6" />}
    </svg>
  );
}
