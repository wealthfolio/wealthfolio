import {
  dismissNativeSheet,
  listenNativeSheet,
  presentNativeSheet,
  updateNativeSheet,
  type NativeSheetContent,
  type UnlistenFn,
} from "@/adapters";
import { useDirection } from "@wealthfolio/ui";
import { useEffect, useEffectEvent, useId, useRef, useState, type ReactNode } from "react";
import { drawAvatar, drawIcon, toHexColor } from "./draw-icon";

export interface NativeListSheetRow {
  id: string;
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  /** Shared by rows with the same icon, for it to be drawn once; the row's id if absent. */
  iconKey?: string;
  /** The icon is a profile avatar, which keeps its colours. */
  isAvatar?: boolean;
  /** The current destination. */
  isActive?: boolean;
  isDisabled?: boolean;
  /** Replaces the title and subtitle for VoiceOver. */
  accessibilityLabel?: string;
  onSelect?: () => void;
}

export interface NativeListSheetSection {
  title?: string;
  rows: NativeListSheetRow[];
}

interface NativeListSheetProps {
  title: string;
  closeLabel: string;
  /** Sections without rows are left out. */
  sections: NativeListSheetSection[];
  /** Adds a search field. The rows are filtered by whoever renders this. */
  search?: { placeholder: string; emptyText: string; onChange: (text: string) => void };
  /** A chevron at the end of each row, for rows that open a page. */
  showsChevrons?: boolean;
  /** The sheet is gone, however it was closed. */
  onClose: () => void;
  /** The sheet can't be presented: show a web one instead. */
  onUnavailable: () => void;
}

const warn = (error: unknown) => console.warn("Native sheet:", error);

/**
 * One of the iOS app's system sheets with a list, presented while this is mounted. It
 * renders only the rows' icons and the theme's colours, hidden, for the native sheet to
 * be given them.
 */
export function NativeListSheet({
  title,
  closeLabel,
  sections,
  search,
  showsChevrons = false,
  onClose,
  onUnavailable,
}: NativeListSheetProps) {
  const sheetId = useId();
  const iconsRef = useRef<HTMLDivElement>(null);
  const colorsRef = useRef<HTMLDivElement>(null);
  const rtl = useDirection() === "rtl";
  // What the open sheet shows, or null before it opens.
  const [shownKey, setShownKey] = useState<string | null>(null);

  const rows = sections.flatMap((section) => section.rows);
  const icons = new Map(
    rows.filter((row) => row.icon).map((row) => [row.iconKey ?? row.id, row] as const),
  );
  const content: Omit<NativeSheetContent, "icons"> = {
    sections: sections
      .filter((section) => section.rows.length > 0)
      .map((section) => ({
        title: section.title,
        rows: section.rows.map((row) => ({
          id: row.id,
          title: row.title,
          subtitle: row.subtitle,
          iconKey: row.icon ? (row.iconKey ?? row.id) : undefined,
          isAvatar: row.isAvatar ?? false,
          isActive: row.isActive ?? false,
          isDisabled: row.isDisabled ?? false,
          accessibilityLabel: row.accessibilityLabel,
        })),
      })),
  };
  // The rows are new objects on every render; only what the sheet shows matters.
  const contentKey = JSON.stringify(content);

  const drawContent = useEffectEvent(async (): Promise<NativeSheetContent> => {
    const drawn: Record<string, string> = {};
    await Promise.all(
      Array.from(iconsRef.current?.children ?? [], async (element) => {
        const key = (element as HTMLElement).dataset.iconKey!;
        const draw = icons.get(key)?.isAvatar ? drawAvatar : drawIcon;
        // Without its icon a row gets a placeholder.
        await draw(element).then((icon) => (drawn[key] = icon), warn);
      }),
    );
    return { ...content, icons: drawn };
  });

  const present = useEffectEvent(async (isCancelled: () => boolean) => {
    const key = contentKey;
    const drawnContent = await drawContent();
    if (isCancelled()) return;
    await presentNativeSheet({
      sheetId,
      title,
      closeLabel,
      content: drawnContent,
      search: search && { placeholder: search.placeholder, emptyText: search.emptyText },
      showsChevrons,
      rtl,
      dark: document.documentElement.classList.contains("dark"),
      textScale: parseFloat(getComputedStyle(document.documentElement).fontSize) / 16,
      colors: readColors(colorsRef.current!),
    });
    if (!isCancelled()) setShownKey(key);
  });
  const handleRowSelected = useEffectEvent((id: string) => {
    rows.find((row) => row.id === id)?.onSelect?.();
  });
  const handleSearchChanged = useEffectEvent((text: string) => search?.onChange(text));
  const handleDismissed = useEffectEvent(() => onClose());
  const giveUp = useEffectEvent((error: unknown) => {
    warn(error);
    onUnavailable();
  });

  useEffect(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | undefined;
    const open = async () => {
      const stop = await listenNativeSheet(sheetId, {
        onRowSelected: (id) => handleRowSelected(id),
        onSearchChanged: (text) => handleSearchChanged(text),
        onDismissed: () => handleDismissed(),
      });
      if (cancelled) {
        void stop().catch(warn);
        return;
      }
      unlisten = stop;
      await present(() => cancelled);
    };
    open().catch((error: unknown) => {
      if (!cancelled) giveUp(error);
    });
    return () => {
      cancelled = true;
      void unlisten?.().catch(warn);
      void dismissNativeSheet(sheetId).catch(warn);
    };
  }, [sheetId]);

  useEffect(() => {
    if (shownKey === null || shownKey === contentKey) return;
    let cancelled = false;
    const update = async () => {
      const drawnContent = await drawContent();
      if (cancelled) return;
      await updateNativeSheet(sheetId, drawnContent);
      if (!cancelled) setShownKey(contentKey);
    };
    update().catch(warn);
    return () => {
      cancelled = true;
    };
  }, [sheetId, shownKey, contentKey]);

  return (
    <div aria-hidden="true" className="hidden">
      <div ref={iconsRef}>
        {Array.from(icons, ([key, row]) => (
          <span key={key} data-icon-key={key}>
            {row.icon}
          </span>
        ))}
      </div>
      <div ref={colorsRef}>
        <span className="text-foreground" />
        <span className="text-muted-foreground" />
        <span className="text-background" />
        <span className="text-primary" />
        <span className="text-border/70" />
      </div>
    </div>
  );
}

/** The theme's colours, from the swatches above. */
function readColors(swatches: HTMLElement) {
  const [text, mutedText, background, activeText, separator] = Array.from(
    swatches.children,
    (swatch) => toHexColor(getComputedStyle(swatch).color),
  );
  return { text, mutedText, background, activeText, separator };
}
