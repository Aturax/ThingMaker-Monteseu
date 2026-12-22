import { useMemo } from "react";
import type { ToolPatch } from "@thingmaker/contracts";
import { t } from "../i18n";
import { toolImages, viewedPictures } from "../toolImages";
import { BlockImage, imageSource, InlineImage } from "./InlineImage";

/**
 * Shared desktop/Android tool detail: encoded image blocks become pictures,
 * and a tool that viewed a picture without returning it (Codex's View image)
 * shows the file it names under its input.
 */
export function ToolPayloads({ patch, workspaceId }: { patch: ToolPatch; workspaceId: string }) {
  const sections = useMemo(() => {
    const seen = new Set<string>();
    return [[t("Input"), patch.rawInput], [t("Output"), patch.rawOutput], [t("Content"), patch.content]]
      .filter(([, value]) => value !== null && value !== undefined)
      .map(([label, value]) => {
        const { detail, images } = toolImages(value);
        return { label: label as string, detail, images: images.filter((image) => {
          const key = image.full?.id ?? (image.data ? imageSource(image.data, image.mimeType) : image.uri);
          if (!key) return true;
          if (seen.has(key)) return false;
          seen.add(key);
          return true;
        }) };
      });
  }, [patch.rawInput, patch.rawOutput, patch.content]);
  // Only when the result brought no picture of its own, so a read that
  // returns the image still shows it once.
  const viewed = useMemo(() => (sections.some((section) => section.images.length > 0) ? [] : viewedPictures(patch)), [sections, patch]);
  return <>{sections.map(({ label, detail, images }, index) => (
    <section className="tool-payload" key={label}>
      <h4>{label}</h4>
      <pre className="text">{JSON.stringify(detail, null, 2)}</pre>
      <div className="tool-images">
        {images.map((image, imageIndex) => (
          <BlockImage data={image.data} full={image.full} key={imageIndex} mimeType={image.mimeType} uri={image.uri} workspaceId={workspaceId} />
        ))}
        {index === 0 && viewed.map((path) => (path.startsWith("/") || path.startsWith("~/")
          ? <InlineImage key={path} local={path} relative={path.split("/").pop() ?? path} workspaceId={workspaceId} />
          : <InlineImage key={path} relative={path.replace(/^\.\//, "")} workspaceId={workspaceId} />))}
      </div>
    </section>
  ))}</>;
}
