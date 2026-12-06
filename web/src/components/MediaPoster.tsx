import { useEffect, useState } from "react";
import { Film, Tv } from "lucide-react";
import { tmdbPosterUrl } from "../lib/format";

interface MediaPosterProps {
  title: string;
  originalTitle?: string | null;
  year?: number | null;
  mediaType?: string | null;
  posterPath?: string | null;
  size?: "w185" | "w342" | "w500";
  compact?: boolean;
  className?: string;
}

/**
 * Real TMDB poster with graceful editorial obsidian/brass fallback when posterPath
 * is absent or TMDB image CDN is unreachable.
 */
export function MediaPoster({
  title,
  originalTitle,
  year,
  mediaType,
  posterPath,
  size = "w342",
  compact = false,
  className = "",
}: MediaPosterProps) {
  const src = tmdbPosterUrl(posterPath, size);
  const [loaded, setLoaded] = useState(false);

  useEffect(() => {
    setLoaded(false);
  }, [src]);

  // Deterministic subtle warm hue shift per title
  const hash = title.split("").reduce((acc, ch) => acc + ch.charCodeAt(0), 0);
  const variants = [
    { glow: "rgba(224,172,72,0.34)", from: "#23190E", to: "#0E0C0A" },
    { glow: "rgba(186,98,66,0.32)", from: "#241410", to: "#0E0B0A" },
    { glow: "rgba(140,194,155,0.24)", from: "#131C16", to: "#0C0D0B" },
    { glow: "rgba(196,158,108,0.28)", from: "#1F1912", to: "#0D0C0A" },
  ];
  const tone = variants[hash % variants.length];

  return (
    <div
      className={`relative overflow-hidden select-none ${className}`}
      style={{
        background: `radial-gradient(circle at 50% 34%, ${tone.glow}, transparent 68%), linear-gradient(180deg, ${tone.from} 0%, ${tone.to} 100%)`,
      }}
    >
      {/* Editorial Fallback Surface */}
      <div className="relative z-10 flex h-full w-full flex-col justify-between p-2">
        <div className="flex items-center justify-between font-tech text-[8px] uppercase tracking-[0.16em] text-[#C7BCA9]/75">
          <span>{year ?? (mediaType === "tv" ? "TV" : "FILM")}</span>
          {!compact && (
            <span className="opacity-65">
              {mediaType === "tv" ? <Tv className="h-2.5 w-2.5" /> : <Film className="h-2.5 w-2.5" />}
            </span>
          )}
        </div>

        <div className="space-y-0.5">
          <div
            className={`font-editorial line-clamp-2 font-medium leading-tight text-[#FAF4E8] ${
              compact ? "text-[10px]" : "text-sm"
            }`}
          >
            {title}
          </div>
          {!compact && originalTitle && originalTitle !== title && (
            <div className="truncate font-tech text-[9px] text-[#A89E8E]/80">
              {originalTitle}
            </div>
          )}
        </div>
      </div>

      {/* Live TMDB Image Overlay */}
      {src && (
        <img
          src={src}
          alt={title}
          loading="lazy"
          onLoad={() => setLoaded(true)}
          onError={() => setLoaded(false)}
          className={`absolute inset-0 z-20 h-full w-full object-cover transition-opacity duration-300 ${
            loaded ? "opacity-100" : "opacity-0"
          }`}
        />
      )}
    </div>
  );
}
