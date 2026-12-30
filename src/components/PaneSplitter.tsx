import { useRef } from "react";

type Props = {
  label: string;
  onDrag: (deltaX: number) => void;
};

export function PaneSplitter({ label, onDrag }: Props) {
  const lastX = useRef(0);

  return (
    <div
      className="pane-splitter"
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      onPointerDown={(event) => {
        event.preventDefault();
        lastX.current = event.clientX;
        const target = event.currentTarget;
        target.setPointerCapture(event.pointerId);
        const onMove = (moveEvent: PointerEvent) => {
          const delta = moveEvent.clientX - lastX.current;
          lastX.current = moveEvent.clientX;
          if (delta !== 0) {
            onDrag(delta);
          }
        };
        const onUp = () => {
          target.releasePointerCapture(event.pointerId);
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
        };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      }}
    />
  );
}
