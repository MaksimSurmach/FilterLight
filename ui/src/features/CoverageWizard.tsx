import { useId, useState } from "react";
import type { FilterInspection, InspectOptions } from "../api/contracts";
import type {
  CoverageBranch,
  CoverageMember,
  FilterBinding,
  SoundConfig,
} from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Field } from "../shared/ui";
import "./coverage.css";

export interface WizardProps {
  page: FilterInspection;
  disabled: boolean;
  inspect(options: InspectOptions, done: () => void): void;
  bindings: FilterBinding[];
  bind(bindings: FilterBinding[]): void;
  sounds?: Record<string, SoundConfig>;
  previousEvents?: string[];
}

interface Choice {
  branch: CoverageBranch;
  member?: CoverageMember;
  id: string;
}

const risks: Record<string, string> = {
  hidden: "Hidden in this filter",
  minimal: "Minimal visibility",
  duplicate: "Duplicate rule",
  audio: "Unsupported audio",
  continue: "Continue can change the result",
  import: "An earlier import is unresolved",
  unknown: "Unsupported or conflicting condition",
  partial: "Partial or ambiguous selector",
  limit: "Analysis limit reached",
  uncertain: "An earlier rule cannot be resolved",
  conditional: "Earlier conditions may prevent a match",
  shadowed: "An earlier rule takes precedence",
};
const consequences: Record<string, string> = {
  custom: "Copy the original audio",
  builtin: "Replace the built-in alert with the bundled whistle",
  silent: "Add the bundled whistle",
  unsupported: "Unsupported audio",
};
function scope(branch: CoverageBranch) {
  return [
    branch.category ||
      branch.classes.join(", ") ||
      (branch.unique ? "Possible unique bases" : "Rule"),
    branch.tier,
  ]
    .filter(Boolean)
    .join(" / ");
}
function risk({ branch, member }: Choice) {
  if (branch.reason) return branch.reason;
  if (member) return member.reason;
  if (branch.memberCount !== branch.members.length) return "limit";
  return (
    branch.members.find((m) => m.reason && m.reason !== "conditional")
      ?.reason ??
    branch.members.find((m) => m.reason)?.reason ??
    ""
  );
}
function label(choice: Choice) {
  const { branch, member } = choice;
  if (member) return [member.name, member.range].filter(Boolean).join(" ");
  return branch.memberCount
    ? `Whole rule · ${branch.memberCount} bases`
    : "Whole rule · bases not enumerated";
}
function choices(branch: CoverageBranch, itemSearch: boolean): Choice[] {
  const members = branch.members.map((member) => ({
    branch,
    member,
    id: member.blockId,
  }));
  if (itemSearch || branch.memberCount === 1) return members;
  return [{ branch, id: branch.blockId }, ...members];
}

export interface BindingReview {
  binding: FilterBinding;
  detail: string;
  issue?: string;
}

// Only the core's stable IDs authorize reuse. Matching display names may
// explain a hidden item, but never confer eligibility on a changed rule.
export function reviewBindings(
  prior: FilterBinding[],
  branches: CoverageBranch[],
  previous: CoverageBranch[],
  sounds?: Record<string, SoundConfig>,
): BindingReview[] {
  function index(rows: CoverageBranch[]) {
    const rules = new Map<string, Choice>();
    const repeated = new Set<string>();
    for (const branch of rows) {
      const byId = new Map<string, Choice>();
      byId.set(branch.blockId, { branch, id: branch.blockId });
      for (const member of branch.members) {
        if (member.blockId !== branch.blockId || branch.memberCount === 1)
          byId.set(member.blockId, { branch, member, id: member.blockId });
      }
      for (const [id, choice] of byId) {
        if (rules.has(id)) repeated.add(id);
        rules.set(id, choice);
      }
    }
    return { rules, repeated };
  }
  const current = index(branches);
  const old = index(previous);
  const hidden = new Set(
    branches
      .filter((b) => b.kind === "Hide")
      .flatMap((b) => b.members.map((m) => m.name)),
  );
  return prior.map((binding) => {
    const id = binding.blockId;
    const matched = current.rules.get(id);
    const before = old.rules.get(id);
    if (!matched) {
      const hint = before?.member && hidden.has(before.member.name);
      return {
        binding,
        detail: before ? label(before) : id,
        issue: hint
          ? "A hidden rule mentions this item"
          : "Rule changed or missing",
      };
    }
    const { branch } = matched;
    const reason = current.repeated.has(id) ? "duplicate" : risk(matched);
    const mode = sounds?.[binding.eventName]?.mode;
    const issue = reason
      ? (risks[reason] ?? "Unresolved")
      : branch.kind !== "Show"
        ? "Not a visible rule"
        : mode === "original" && branch.audio !== "custom"
          ? "Original audio unavailable"
          : undefined;
    const audio =
      mode === "custom"
        ? "Configured sound"
        : mode === "default"
          ? "Configured whistle"
          : consequences[branch.audio];
    const detail = [
      label(matched),
      scope(branch),
      `Line ${branch.line}`,
      !issue && audio,
    ]
      .filter(Boolean)
      .join(" · ");
    return { binding, detail, issue };
  });
}

export function CoverageWizard({
  page,
  disabled,
  inspect,
  bindings,
  bind,
  sounds,
  previousEvents = [],
}: WizardProps) {
  const tr = useTranslate();

  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<InspectOptions["kind"]>("item");
  const [active, setActive] = useState<InspectOptions>({});
  const [history, setHistory] = useState<number[]>([]);
  const [selected, setSelected] = useState<Choice[]>([]);
  const [eventName, setEventName] = useState("drop-alert");
  const [exceptions, setExceptions] = useState<Record<string, string>>({});
  const [approved, setApproved] = useState(false);
  const eventList = useId();
  const branches = page.coverage ?? [];
  const itemSearch = active.kind === "item" && !!active.query;
  const eligible = branches.flatMap((branch) => {
    const options = choices(branch, itemSearch);
    const group = options.find((option) => !option.member);
    if (group && !risk(group)) return [group];
    return options.filter((option) => option.member && !risk(option));
  });
  const excluded =
    branches.some(
      (branch) =>
        branch.reason || branch.members.some((member) => member.reason),
    ) ||
    !!page.nextCoverageOffset ||
    history.length > 0 ||
    page.importLines.length > 0;
  const existing = new Map(
    bindings.map((binding) => [binding.blockId, binding.eventName]),
  );
  const names = [...new Set([...previousEvents, ...existing.values()])];
  const audioKeys = new Set(selected.map(({ branch }) => branch.audioKey));
  const plan = selected.map((choice) => {
    const { branch, id } = choice;
    // The generator owns one WAV per event. Separate differing input paths before publication.
    const distinct = audioKeys.size > 1 && branch.audioKey;
    const name =
      exceptions[id] ??
      (distinct ? `${eventName}-${branch.audioKey.slice(0, 8)}` : eventName);
    const mode = sounds?.[name]?.mode;
    const action =
      mode === "custom"
        ? "Use the configured custom sound"
        : mode === "default"
          ? "Use the configured whistle"
          : consequences[branch.audio];
    const conflict = mode === "original" && branch.audio !== "custom";
    return { choice, name, action, conflict };
  });
  const conflicts = plan.some(
    ({ choice, name, conflict }) =>
      conflict ||
      !/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(name) ||
      name.endsWith(".") ||
      plan.some(
        (other) =>
          other.name.toLowerCase() === name.toLowerCase() &&
          (other.name !== name ||
            other.choice.branch.audioKey !== choice.branch.audioKey),
      ) ||
      (choice.member &&
        choice.id !== choice.branch.blockId &&
        plan.some(
          (other) =>
            other.choice.id === choice.branch.blockId && other.name === name,
        )),
  );
  function search(options: InspectOptions, offsets: number[] = []) {
    setApproved(false);
    inspect({ coverage: true, ...options }, () => {
      setActive(options);
      setHistory(offsets);
      setQuery(options.query ?? "");
      setKind(options.kind);
    });
  }
  function choose(items: Choice[], add: boolean) {
    const changed = new Set(items.map((item) => item.id));
    const remaining = selected.filter((item) => !changed.has(item.id));
    setSelected(add ? [...remaining, ...items] : remaining);
    setApproved(false);
  }
  function option(choice: Choice) {
    const reason = risk(choice);
    const checked = selected.some((item) => item.id === choice.id);
    return (
      <label key={choice.id} className="coverage-choice">
        <input
          type="checkbox"
          checked={checked}
          disabled={disabled || (!!reason && reason !== "conditional")}
          onChange={(event) => choose([choice], event.currentTarget.checked)}
        />
        <span>
          {label(choice)}
          {existing.has(choice.id) && (
            <small> · {existing.get(choice.id)}</small>
          )}
          {reason && (
            <small className="coverage-risk">
              {" "}
              · {tr(risks[reason] ?? "Unresolved")}
            </small>
          )}
        </span>
      </label>
    );
  }
  return (
    <div className="patch-browser coverage">
      <strong>{tr("Choose a group or an exact base")}</strong>
      <p className="muted">
        {tr(
          "Select rules from this source, then add exceptions for individual bases or stacks. Assignments keep these rules until you review a changed filter.",
        )}
      </p>
      <div className="coverage-tools">
        <button
          type="button"
          disabled={disabled}
          onClick={() => search({ query: "Currency", kind: "class" })}
        >
          {tr("Currency")}
        </button>
        <button
          type="button"
          disabled={disabled}
          onClick={() => search({ query: "Unique" })}
        >
          {tr("Possible unique bases")}
        </button>
        {["Divine Orb", "Chaos Orb"].map((name) => (
          <button
            type="button"
            key={name}
            disabled={disabled}
            onClick={() => search({ query: name, kind: "item" })}
          >
            {name}
          </button>
        ))}
        <button type="button" disabled={disabled} onClick={() => search({})}>
          {tr("All rules")}
        </button>
      </div>
      <form
        className="rule-search"
        onSubmit={(event) => {
          event.preventDefault();
          if (!disabled) search({ kind, query: query.trim() });
        }}
      >
        <Field label={tr("Match by")}>
          <select
            disabled={disabled}
            value={kind ?? ""}
            onChange={(event) => {
              const type = event.currentTarget.value;
              setKind(type === "item" || type === "class" ? type : undefined);
            }}
          >
            <option value="item">{tr("Base name")}</option>
            <option value="class">{tr("Class")}</option>
            <option value="">{tr("Group, tier or rule")}</option>
          </select>
        </Field>
        <Field label={tr("Filter search")}>
          <input
            type="search"
            disabled={disabled}
            value={query}
            maxLength={128}
            placeholder={tr("Divine Orb or currency/b")}
            onChange={(event) => setQuery(event.currentTarget.value)}
          />
        </Field>
        <button type="submit" disabled={disabled}>
          {tr("Search rules")}
        </button>
      </form>
      <div className="coverage-tools">
        <strong>
          {active.query || "All rules"} · {branches.length} {tr("on this page")}
        </strong>
        <button
          type="button"
          disabled={disabled || !eligible.length}
          onClick={() => choose(eligible, true)}
        >
          {tr("Select eligible on page (")}
          {eligible.length})
        </button>
        <button
          type="button"
          disabled={disabled || !selected.length}
          onClick={() => choose(selected, false)}
        >
          {tr("Clear selection")}
        </button>
      </div>
      {page.importLines.length > 0 && (
        <p className="coverage-risk">
          {tr("Imported rules are unresolved from line")} {page.importLines[0]}.
        </p>
      )}
      {branches.some((branch) => branch.earlier.length > 0) && (
        <p className="coverage-risk">
          {tr(
            "Ranges show examples for drops that reach each rule. Other conditions can prevent a match. Up to 16 earlier lines are listed per rule.",
          )}
        </p>
      )}
      {branches.some((branch) => branch.unique) && (
        <p className="muted">
          {tr(
            "Unique bases can match several items. A base alone cannot identify a unique or its price.",
          )}
        </p>
      )}
      {!branches.length && (
        <p>
          {tr("No matching rules. Try a shorter name or browse all rules.")}
        </p>
      )}
      <div className="coverage-scroll">
        {branches.map((branch) => {
          const options = choices(branch, itemSearch);
          const first = options[0];
          return (
            <div className="coverage-branch" key={branch.line}>
              <div className="coverage-tools">
                <strong>
                  {tr("Line")} {branch.line} · {branch.kind}
                </strong>
                <span>{scope(branch)}</span>
                {branch.category && branch.tier && (
                  <button
                    className="text-button"
                    type="button"
                    disabled={disabled}
                    onClick={() =>
                      search({ query: `${branch.category}/${branch.tier}` })
                    }
                  >
                    {tr("Find this tier")}
                  </button>
                )}
              </div>
              <small>
                {[
                  ...branch.classes,
                  ...branch.conditions,
                  consequences[branch.audio],
                ].join(" · ")}
              </small>
              {branch.earlier.length > 0 && (
                <small>
                  {tr("Earlier rules · lines")} {branch.earlier.join(", ")}
                </small>
              )}
              {first && option(first)}
              {itemSearch
                ? options.slice(1).map(option)
                : options.length > 1 && (
                    <details>
                      <summary>
                        {tr("Individual bases and exceptions (")}
                        {options.length - 1})
                      </summary>
                      {options.slice(1).map(option)}
                    </details>
                  )}
              {branch.memberCount > branch.members.length && (
                <small>
                  {tr("Showing")} {branch.members.length} {tr("of")}{" "}
                  {branch.memberCount}{" "}
                  {tr("bases. Search for a base to narrow this rule.")}
                </small>
              )}
            </div>
          );
        })}
      </div>
      {(history.length > 0 || page.nextCoverageOffset != null) && (
        <div className="coverage-tools">
          <button
            type="button"
            disabled={disabled || history.length === 0}
            onClick={() =>
              search(
                { ...active, coverageOffset: history.at(-1) },
                history.slice(0, -1),
              )
            }
          >
            {tr("Previous rules")}
          </button>
          <button
            type="button"
            disabled={disabled || page.nextCoverageOffset == null}
            onClick={() =>
              search({ ...active, coverageOffset: page.nextCoverageOffset }, [
                ...history,
                active.coverageOffset ?? 0,
              ])
            }
          >
            {tr("Next rules")}
          </button>
          <small>{tr("Selections stay in review as you browse.")}</small>
        </div>
      )}
      {selected.length > 0 && (
        <>
          <strong>
            {tr("Review")} {selected.length} {tr("assignments")}
          </strong>
          <p>
            {tr(
              "One event can cover several rules. Give an exception a different name to distinguish it. Exact bases take priority over their group on the same line.",
            )}
          </p>
          <Field label={tr("Shared event name")}>
            <input
              list={eventList}
              value={eventName}
              disabled={disabled}
              onChange={(event) => {
                setEventName(event.currentTarget.value);
                setApproved(false);
              }}
            />
          </Field>
          <datalist id={eventList}>
            {names.map((name) => (
              <option key={name} value={name} />
            ))}
          </datalist>
          {names.length > 0 && (
            <div className="coverage-tools">
              {names.map((name) => (
                <button
                  type="button"
                  key={name}
                  disabled={disabled}
                  onClick={() => {
                    setEventName(name);
                    setApproved(false);
                  }}
                >
                  {name}
                </button>
              ))}
            </div>
          )}
          {audioKeys.size > 1 && (
            <p className="muted">
              {tr(
                "Different original samples use separate event names. You can connect them to the same automation.",
              )}
            </p>
          )}
          <div className="coverage-scroll">
            {plan.map(({ choice, name, action }) => (
              <div className="coverage-review" key={choice.id}>
                <span>
                  {tr("Line")} {choice.branch.line} · {label(choice)}
                  {risk(choice) && (
                    <small className="coverage-risk">
                      {" "}
                      · {tr(risks[risk(choice)] ?? "Unresolved")}
                      {tr(". Only this rule is selected.")}
                    </small>
                  )}
                  <small>{action}</small>
                  {existing.has(choice.id) && (
                    <small>
                      {tr("Currently bound to")} {existing.get(choice.id)}
                    </small>
                  )}
                </span>
                <input
                  disabled={disabled}
                  list={eventList}
                  aria-label={`Event for line ${choice.branch.line} ${label(choice)}`}
                  value={name}
                  onChange={(event) => {
                    setExceptions({
                      ...exceptions,
                      [choice.id]: event.currentTarget.value,
                    });
                    setApproved(false);
                  }}
                />
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => choose([choice], false)}
                >
                  {tr("Exclude")}
                </button>
              </div>
            ))}
          </div>
          {conflicts && (
            <p className="coverage-risk">
              {tr(
                "Use valid event names and different names for exceptions or distinct samples. Original audio requires a custom file.",
              )}
            </p>
          )}
          <p className="muted">
            {tr(
              "Original audio must be readable under this game's My Games folder. Compatible WAVs keep their bytes. Other supported audio is converted. Directive volume is preserved. Built-in game samples cannot be copied.",
            )}
          </p>
          <label className="coverage-choice">
            <input
              type="checkbox"
              disabled={disabled}
              checked={approved}
              onChange={(event) => setApproved(event.currentTarget.checked)}
            />
            <span>
              {tr("I approve these event and audio changes.")}
              {excluded &&
                tr(" Unselected and unresolved branches stay unchanged.")}
            </span>
          </label>
          <button
            className="outline"
            type="button"
            disabled={disabled || !approved || conflicts}
            onClick={() => {
              bind(
                plan.map(({ choice, name }) => ({
                  blockId: choice.id,
                  eventName: name,
                })),
              );
              setSelected([]);
              setExceptions({});
              setApproved(false);
            }}
          >
            {tr("Apply reviewed bindings")}
          </button>
        </>
      )}
    </div>
  );
}
