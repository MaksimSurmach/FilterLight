import { useState } from "react";
import type { SoundFolderResult } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { ErrorNotice, Field } from "../shared/ui";
import { useTask } from "../shared/useTask";
import type { ConfigActions } from "./configuration";

export const folderUnavailable =
  "Choose a writable local folder outside the game installation.";
export const reloadFolder =
  "Regenerate the filter copy and reload it in the game to use the new sound folder.";

export function SoundFolder({
  game,
  actions,
  initial,
}: {
  game: "poe1" | "poe2";
  actions: ConfigActions;
  initial?: string;
}) {
  const tr = useTranslate();
  const [path, setPath] = useState(initial ?? "");
  const [result, setResult] = useState<SoundFolderResult>();
  const task = useTask();
  const status = {
    candidate: tr("Cloud Files candidate"),
    unavailable: tr(folderUnavailable),
    oplock: tr("Cloud Files unavailable. Auto will try Oplock."),
    unsupported_volume: tr("Cloud Files unavailable. Auto will try Oplock."),
    sync_root: tr("Inside a sync folder. Auto will try Oplock."),
    unknown: tr("Cloud Files status unknown"),
  };
  return (
    <div>
      <Field label={tr("Sound folder")}>
        <input
          name={`${game}.folder`}
          value={path}
          maxLength={1024}
          placeholder={tr("Automatic")}
          onChange={(e) => setPath(e.currentTarget.value)}
        />
      </Field>
      <p>
        {tr(
          "Leave empty to find a Cloud Files folder automatically. Auto tries Oplock if needed.",
        )}
      </p>
      <div className="actions">
        <button
          type="button"
          disabled={task.busy || !actions.can("sounds.folders")}
          onClick={() =>
            void task.run(async () => {
              setResult(await actions.client.call("sounds.folders", { game }));
              return undefined;
            })
          }
        >
          {tr("Find folders")}
        </button>
        {path && (
          <button type="button" onClick={() => setPath("")}>
            {tr("Automatic")}
          </button>
        )}
      </div>
      <ErrorNotice error={task.error} />
      {result?.active && (
        <p>
          {tr("Current folder")} · {result.active}
        </p>
      )}
      {result?.folders.map((item) => (
        <p key={item.path}>
          <button
            type="button"
            disabled={item.status === "unavailable"}
            aria-pressed={path === item.path}
            onClick={() => setPath(item.path)}
          >
            {item.path}
          </button>{" "}
          {status[item.status]}
        </p>
      ))}
      {path.trim() !== (initial ?? "") && <p>{tr(reloadFolder)}</p>}
    </div>
  );
}
