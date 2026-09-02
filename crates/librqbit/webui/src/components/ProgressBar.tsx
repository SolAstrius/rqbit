const variantClassNames = {
  warn: "bg-warning-bg text-white",
  info: "bg-primary-bg text-white",
  success: "bg-success-bg text-white",
  error: "bg-error-bg text-white",
};

export const ProgressBar: React.FC<{
  now: number;
  label?: string | null;
  variant?: "warn" | "info" | "success" | "error";
  classNames?: string;
}> = ({ now, variant, label, classNames }) => {
  const progressLabel = label ?? `${now.toFixed(2)}%`;

  const variantClassName =
    variantClassNames[variant ?? "info"] ?? variantClassNames["info"];

  const clamped = Math.max(0, Math.min(100, now));

  // The label used to live INSIDE the filled part, so anything under a few
  // percent — including 0 — rendered a bar with no text at all, and the states
  // that most need explaining ("no files selected", a download that just
  // started) were the ones that said nothing. Fill and label are now separate
  // layers: the fill shows the number, the label always sits on the full track.
  return (
    <div
      className={`relative w-full bg-divider rounded-full mb-1 overflow-hidden ${classNames}`}
    >
      <div
        className={`h-full absolute inset-y-0 left-0 transition-all ${variantClassName}`}
        style={{ width: `${clamped}%` }}
      />
      <div className="relative text-sm font-medium text-center leading-none py-0.5 px-2 mix-blend-luminosity">
        {progressLabel}
      </div>
    </div>
  );
};
