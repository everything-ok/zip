import { useEffect, useState } from "react";
import { Scale, ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "./ui";
import { readLicenseFile } from "../lib/ipc";

const REPO_URL = "https://github.com/everything-ok/zip";

type LicenseFile = "LICENSE" | "NOTICE" | "PRIVACY.md";

interface Entry {
  key: LicenseFile;
  titleKey: string;
  fallback: string;
}

/**
 * 开源许可与隐私政策面板。
 *
 * 存在意义有三：
 *  1. MIT 协议要求"软件的所有副本或实质部分"都附带许可文本 —— 应用内展示
 *     是署名义务的一部分；
 *  2. 微软商店要求应用内提供「用户协议」与「隐私政策」入口（≤4 次点击可达）；
 *  3. 让用户清楚自己的权利，以及应用到底会不会碰他们的数据。
 */
export function LicensePanel() {
  const { t } = useTranslation();
  const [tab, setTab] = useState<LicenseFile>("LICENSE");
  const [content, setContent] = useState<string>("");
  const [error, setError] = useState<string>("");
  const [loading, setLoading] = useState(false);

  const entries: Entry[] = [
    { key: "LICENSE", titleKey: "license.mit", fallback: "MIT 协议" },
    { key: "NOTICE", titleKey: "license.notice", fallback: "第三方声明" },
    { key: "PRIVACY.md", titleKey: "license.privacy", fallback: "隐私政策" },
  ];

  useEffect(() => {
    let active = true;
    setLoading(true);
    setError("");
    readLicenseFile(tab)
      .then((text) => {
        if (active) setContent(text);
      })
      .catch((e) => {
        if (active) {
          setContent("");
          setError(String(e));
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [tab]);

  return (
    <div className="flex flex-col gap-3">
      <div className="rounded-lg bg-indigo-50 px-3 py-2 text-xs leading-relaxed text-indigo-600 dark:bg-indigo-950/40 dark:text-indigo-300">
        {t("license.notice")}
      </div>

      <div className="flex gap-1 rounded-lg bg-zinc-100 p-1 dark:bg-zinc-800">
        {entries.map((e) => (
          <button
            key={e.key}
            onClick={() => setTab(e.key)}
            className={`flex-1 rounded-md px-2 py-1.5 text-xs font-medium transition-colors ${
              tab === e.key
                ? "bg-white text-indigo-600 shadow-sm dark:bg-zinc-900 dark:text-indigo-300"
                : "text-zinc-500 hover:text-zinc-700 dark:text-zinc-400 dark:hover:text-zinc-200"
            }`}
          >
            {t(e.titleKey, e.fallback)}
          </button>
        ))}
      </div>

      <div className="max-h-[240px] min-h-[160px] overflow-auto rounded-lg border border-zinc-200 bg-zinc-50 p-3 dark:border-zinc-800 dark:bg-zinc-950/40">
        {loading ? (
          <p className="text-xs text-zinc-400">{t("common.loading")}</p>
        ) : error ? (
          <p className="text-xs text-red-500">{error}</p>
        ) : (
          <pre className="whitespace-pre-wrap break-words font-mono text-[11px] leading-relaxed text-zinc-600 dark:text-zinc-300">
            {content}
          </pre>
        )}
      </div>

      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] text-zinc-400">
          <Scale size={12} /> {t("license.source")}
        </span>
        <Button
          variant="ghost"
          className="px-2 py-1 text-xs"
          onClick={() => {
            void import("@tauri-apps/plugin-opener").then(({ openUrl }) =>
              openUrl(`${REPO_URL}/blob/main/${tab}`)
            );
          }}
        >
          {t("license.viewOnGitHub")} <ExternalLink size={12} />
        </Button>
      </div>
    </div>
  );
}
