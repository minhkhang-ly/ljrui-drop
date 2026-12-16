interface Props {
  samples: number[];
  id: string;
}

export function SpeedSparkline({ samples, id }: Props) {
  const safeSamples = samples.length >= 2 ? samples : [0, samples[0] ?? 0];
  const width = 180;
  const height = 28;
  const padY = 3;
  const maxVal = Math.max(...safeSamples, 1);

  const points = safeSamples.map((val, idx) => {
    const x = (idx / (safeSamples.length - 1)) * width;
    const y = height - padY - (val / maxVal) * (height - padY * 2);
    return `${x.toFixed(1)},${y.toFixed(1)}`;
  });

  const linePath = `M ${points.join(" L ")}`;
  const areaPath = `${linePath} L ${width},${height} L 0,${height} Z`;
  const gradId = `spark-${id.replace(/[^a-zA-Z0-9]/g, "")}`;
  const peak = Math.max(...safeSamples);

  return (
    <div className="flex items-center gap-2">
      <svg
        viewBox={`0 0 ${width} ${height}`}
        className="h-7 w-full max-w-[180px] overflow-visible"
        preserveAspectRatio="none"
        aria-label="Biểu đồ tốc độ truyền"
      >
        <defs>
          <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#00D4FF" stopOpacity="0.34" />
            <stop offset="100%" stopColor="#2563EB" stopOpacity="0.02" />
          </linearGradient>
        </defs>
        <path d={areaPath} fill={`url(#${gradId})`} />
        <path
          d={linePath}
          fill="none"
          stroke="#00D4FF"
          strokeWidth="1.6"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
      <span className="shrink-0 font-mono text-[10px] text-slate-500 tabular-nums">
        đỉnh {peak.toFixed(1)} MB/s
      </span>
    </div>
  );
}
