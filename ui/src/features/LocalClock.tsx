import { Field } from "../shared/ui";

export const weekdays = [
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
  "Sunday",
];

export function LocalClock({
  label,
  minute,
  change,
}: {
  label: string;
  minute: number;
  change(minute: number): void;
}) {
  const time = [Math.floor(minute / 60), minute % 60]
    .map((part) => String(part).padStart(2, "0"))
    .join(":");
  return (
    <Field label={label}>
      <input
        type="time"
        required
        value={time}
        onChange={(e) => {
          const millis = e.currentTarget.valueAsNumber;
          if (Number.isFinite(millis)) change(Math.floor(millis / 60000));
        }}
      />
    </Field>
  );
}
