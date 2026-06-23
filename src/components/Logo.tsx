import type { Vendor } from "../types";

// SVG logos from logo/ folder (official/simpleicons brand SVGs)
import anthropicLogo from "../../logo/claude.svg";
import openaiLogo from "../../logo/openai.svg";
import openrouterLogo from "../../logo/openrouter.svg";
import deepseekLogo from "../../logo/deepseek.svg";
import zaiLogo from "../../logo/zai.svg";
import minimaxLogo from "../../logo/minimax.svg";
import kimiLogo from "../../logo/kimi.svg";
import geminiLogo from "../../logo/gemini.svg";
import copilotLogo from "../../logo/openai.svg"; // fallback; copilot has no separate logo

const LOGOS: Record<string, string> = {
  anthropic: anthropicLogo,
  openai: openaiLogo,
  openrouter: openrouterLogo,
  deepseek: deepseekLogo,
  zai: zaiLogo,
  minimax: minimaxLogo,
  kimi: kimiLogo,
  gemini: geminiLogo,
  copilot: copilotLogo,
};

export function Logo({
  vendor,
  size = 28,
}: {
  vendor: Vendor;
  size?: number;
}) {
  const key = vendor === "anthropic" ? "anthropic" : vendor;
  const src = LOGOS[key];
  return (
    <img
      src={src}
      alt={`${vendor} logo`}
      style={{
        width: size,
        height: size,
        display: "block",
        objectFit: "contain",
        flexShrink: 0,
      }}
      draggable={false}
    />
  );
}