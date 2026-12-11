import { memo, useEffect, useId, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { api } from "../lib/api";

type MermaidApi = typeof import("mermaid").default;
let mermaidPromise: Promise<MermaidApi> | null = null;
let configuredTheme = "";

/** Loads Mermaid on first use (it's big) and keeps it in step with the theme. */
function loadMermaid(): Promise<MermaidApi> {
  mermaidPromise ??= import("mermaid").then((m) => m.default);
  return mermaidPromise.then((m) => {
    const dark = document.documentElement.dataset.theme === "dark";
    const theme = dark ? "dark" : "default";
    if (theme !== configuredTheme) {
      m.initialize({ startOnLoad: false, theme, securityLevel: "strict", fontFamily: "inherit" });
      configuredTheme = theme;
    }
    return m;
  });
}

export const Mermaid = memo(function Mermaid({ code }: { code: string }) {
  const id = "m" + useId().replace(/[^a-zA-Z0-9]/g, "");
  const [svg, setSvg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const theme = document.documentElement.dataset.theme;

  useEffect(() => {
    let alive = true;
    loadMermaid()
      .then((m) => m.render(id, code))
      .then((r) => alive && (setSvg(r.svg), setError(null)))
      .catch((e) => {
        document.getElementById("d" + id)?.remove();
        if (alive) setError(String(e?.message ?? e));
      });
    return () => {
      alive = false;
    };
  }, [code, id, theme]);

  if (error) {
    return (
      <div className="mermaid-error">
        <div className="muted small">The diagram has an error: {error.split("\n")[0]}</div>
        <pre>
          <code>{code}</code>
        </pre>
      </div>
    );
  }
  if (!svg) return <div className="mermaid-loading muted small">Drawing diagram…</div>;
  return <div className="mermaid" dangerouslySetInnerHTML={{ __html: svg }} />;
});

/** Renders Markdown (GFM) with ```mermaid blocks drawn as diagrams. */
export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="md">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          pre({ children }) {
            // A ```mermaid block arrives as <pre><code class="language-mermaid">.
            const child = (Array.isArray(children) ? children[0] : children) as
              | { props?: { className?: string; children?: unknown } }
              | undefined;
            if (child?.props?.className?.includes("language-mermaid")) {
              return <Mermaid code={String(child.props.children ?? "").replace(/\n$/, "")} />;
            }
            return <pre>{children}</pre>;
          },
          a({ href, children }) {
            return (
              <a
                href={href}
                onClick={(e) => {
                  e.preventDefault();
                  if (href) api.openUrl(href).catch(() => {});
                }}
              >
                {children}
              </a>
            );
          },
          input(props) {
            // GFM task list checkboxes: display only.
            return <input {...props} disabled />;
          },
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
});
