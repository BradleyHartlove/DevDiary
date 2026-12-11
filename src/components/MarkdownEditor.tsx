import { useMemo } from "react";
import CodeMirror, { EditorView } from "@uiw/react-codemirror";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { languages } from "@codemirror/language-data";

export function MarkdownEditor({
  value,
  onChange,
  autoFocus,
}: {
  value: string;
  onChange: (v: string) => void;
  autoFocus?: boolean;
}) {
  const extensions = useMemo(
    () => [markdown({ base: markdownLanguage, codeLanguages: languages }), EditorView.lineWrapping],
    [],
  );
  const dark = document.documentElement.dataset.theme === "dark";
  return (
    <CodeMirror
      className="md-editor"
      value={value}
      onChange={onChange}
      extensions={extensions}
      theme={dark ? "dark" : "light"}
      autoFocus={autoFocus}
      // Start typing after what's there (a new note already has its "# Title").
      onCreateEditor={(view) => view.dispatch({ selection: { anchor: view.state.doc.length } })}
      basicSetup={{ lineNumbers: false, foldGutter: false, highlightActiveLine: false }}
      height="100%"
    />
  );
}
