import { useState } from "react";
import type { FilterInspection, InspectOptions } from "../api/contracts";
import type { FilterBinding, RuleSuggestion } from "../generated/contracts";
import { useTranslate } from "../shared/language";
import { Field } from "../shared/ui";
import { CoverageWizard, type WizardProps } from "./CoverageWizard";

function scope(rule: RuleSuggestion) {
  if (rule.specificBlockId) return `Only ${rule.value}`;
  if (rule.valueCount > 1) return `Whole rule · ${rule.valueCount} values`;
  return rule.match === "exact" ? rule.value : `Contains ${rule.value}`;
}

export function PatchSuggestions(props: WizardProps) {
  if (props.page.coverage) {
    return <CoverageWizard key={props.page.sourceSha256} {...props} />;
  }
  return (
    <LegacySuggestions {...props} bind={(binding) => props.bind([binding])} />
  );
}

function LegacySuggestions({
  page,
  disabled,
  inspect,
  bind,
}: {
  page: FilterInspection;
  disabled: boolean;
  inspect(options: InspectOptions, done: () => void): void;
  bind(binding: FilterBinding): void;
}) {
  const tr = useTranslate();

  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<InspectOptions["kind"]>();
  const [offsets, setOffsets] = useState<number[]>([]);
  const [search, setSearch] = useState<InspectOptions>({});
  const [chosen, setChosen] = useState<RuleSuggestion>();
  const [blockId, setBlockId] = useState(
    page.blocks.length === 1 &&
      !page.nextBlockOffset &&
      page.blocks[0]?.bindable
      ? page.blocks[0].blockId
      : "",
  );
  const [eventName, setEventName] = useState("drop-alert");
  const dirty = (search.query ?? "") !== query.trim() || search.kind !== kind;
  const next = page.nextBlockOffset;
  function clearChoice() {
    setChosen(undefined);
    setBlockId("");
    setEventName("drop-alert");
  }
  function show(options: InspectOptions, history: number[]) {
    clearChoice();
    inspect(options, () => {
      setSearch(options);
      setOffsets(history);
    });
  }
  return (
    <>
      <div className="patch-browser">
        <p>
          {tr(
            "Find an item or class in this filter. The generated copy keeps the original conditions. Your source file stays unchanged.",
          )}
        </p>
        {page.importLines.length > 0 && (
          <p className="muted">
            {tr("Rules from imported files stay unchanged.")}
          </p>
        )}
        <form
          className="rule-search"
          onSubmit={(event) => {
            event.preventDefault();
            if (!disabled)
              show(
                {
                  ...(kind && { kind }),
                  ...(query.trim() && { query: query.trim() }),
                },
                [],
              );
          }}
        >
          <Field label={tr("Match by")}>
            <select
              disabled={disabled}
              value={kind ?? ""}
              onChange={(event) => {
                const type = event.currentTarget.value;
                clearChoice();
                setKind(type === "item" || type === "class" ? type : undefined);
              }}
            >
              <option value="">{tr("Items and classes")}</option>
              <option value="item">{tr("Item (BaseType)")}</option>
              <option value="class">{tr("Item class (Class)")}</option>
            </select>
          </Field>
          <Field label={tr("Item or class name")}>
            <input
              type="search"
              disabled={disabled}
              maxLength={128}
              placeholder={tr("Divine Orb or Currency")}
              value={query}
              onChange={(event) => {
                clearChoice();
                setQuery(event.currentTarget.value);
              }}
            />
          </Field>
          <button type="submit" disabled={disabled}>
            {tr("Search rules")}
          </button>
        </form>
        {!dirty && page.suggestions && (
          <>
            {page.suggestions.length === 0 ? (
              <p className="muted">
                {tr(
                  "No matching suggestions. Try another name or choose a rule by line.",
                )}
              </p>
            ) : (
              <div className="rule-results">
                {page.suggestions.map((rule) => (
                  <button
                    type="button"
                    key={
                      rule.blockId +
                      "/" +
                      rule.kind +
                      "/" +
                      rule.value +
                      "/" +
                      rule.line
                    }
                    disabled={disabled}
                    aria-pressed={chosen === rule}
                    onClick={() => {
                      setChosen(rule);
                      setBlockId(rule.specificBlockId ?? rule.blockId);
                      setEventName(rule.suggestedEvent ?? "drop-alert");
                    }}
                  >
                    <span>
                      <strong>{rule.value}</strong>
                      <small>
                        {rule.kind === "item" ? tr("Item") : tr("Class")}{" "}
                        {tr("· Line")} {rule.line} ·{" "}
                        {rule.match === "exact" ? tr("Exact") : tr("Contains")}
                        {rule.otherConditions ? tr(" · Conditional") : ""}
                        {rule.ambiguous ? tr(" · Multiple rules") : ""}
                        {rule.continues ? tr(" · Continue") : ""}
                      </small>
                    </span>
                    <span>
                      {rule.specificBlockId
                        ? tr("Isolate value")
                        : rule.valueCount > 1
                          ? `All ${rule.valueCount} values`
                          : tr("Use rule")}
                    </span>
                  </button>
                ))}
              </div>
            )}
            {page.suggestionsTruncated && (
              <small>
                {tr("Showing the first matches. Narrow your search for more.")}
              </small>
            )}
          </>
        )}
        {dirty && (
          <small className="muted">
            {tr("Search to update the matches before binding a rule.")}
          </small>
        )}
        {chosen && (
          <p className="trust-note">
            {tr("Line")} {chosen.line} · {scope(chosen)}.{" "}
            {chosen.specificBlockId
              ? tr(
                  "A narrower rule will run first. Other values keep their existing behavior.",
                )
              : tr("This changes the sound for the entire rule.")}{" "}
            {chosen.ambiguous &&
              tr("This name occurs on multiple lines. Check rule order.")}{" "}
            {chosen.continues && tr("Later rules can override this sound.")}
          </p>
        )}
        {chosen?.specificBlockId && (
          <small className="muted">
            {tr(
              "Use one scope per line. Remove any whole-rule binding before isolating values.",
            )}
          </small>
        )}
        {(offsets.length > 0 || next != null) && (
          <div className="discovery-head">
            <button
              type="button"
              disabled={disabled || dirty || !offsets.length}
              onClick={() =>
                show(
                  { ...search, blockOffset: offsets.at(-2) ?? 0 },
                  offsets.slice(0, -1),
                )
              }
            >
              {tr("Previous rules")}
            </button>
            <button
              type="button"
              disabled={disabled || dirty || next == null}
              onClick={() => {
                if (next != null)
                  show({ ...search, blockOffset: next }, [...offsets, next]);
              }}
            >
              {tr("Next rules")}
            </button>
          </div>
        )}
      </div>
      <p className="trust-note">
        {tr(
          "This inspection has no audio preview. Bind event approves replacing a built-in alert or adding a missing one with the bundled sound. Compatible custom WAVs are copied unless overridden.",
        )}
      </p>
      <div className="form-grid">
        <Field label={tr("Filter rule")}>
          <select
            value={blockId}
            disabled={disabled}
            onChange={(event) => {
              setChosen(undefined);
              setBlockId(event.currentTarget.value);
              setEventName("drop-alert");
            }}
          >
            <option value="">{tr("Select a rule")}</option>
            {chosen &&
              !page.blocks.some((block) => block.blockId === blockId) && (
                <option value={blockId}>
                  {tr("Line")} {chosen.line} · {scope(chosen)}
                </option>
              )}
            {page.blocks.map((block) => (
              <option
                key={`${block.blockId}/${block.line}`}
                value={block.blockId}
                disabled={!block.bindable || block.kind !== "Show"}
              >
                {tr("Line")} {block.line} · {block.kind}
                {block.bindable ? "" : tr(" · unavailable")}
              </option>
            ))}
          </select>
        </Field>
        <Field label={tr("Event name")}>
          <input
            value={eventName}
            disabled={disabled}
            spellCheck={false}
            onChange={(event) => setEventName(event.currentTarget.value)}
          />
        </Field>
        <button
          type="button"
          disabled={
            disabled ||
            dirty ||
            !blockId ||
            !/^[A-Za-z0-9._-]{1,128}$/.test(eventName)
          }
          onClick={() => bind({ blockId, eventName })}
        >
          {tr("Bind event")}
        </button>
      </div>
    </>
  );
}
