import { useEffect, useRef, useSyncExternalStore } from "react";

const motion = typeof window === "undefined" ? undefined : window.matchMedia?.("(prefers-reduced-motion: no-preference)");
function subscribe(notify: () => void) {
  motion?.addEventListener("change", notify);
  return () => motion?.removeEventListener("change", notify);
}
const allowed = () => motion?.matches === true;

type Conditions = { home: boolean; theme: string; performance: boolean; foreground: boolean; playing: boolean };
export function canAnimate({ home, theme, performance, foreground, playing }: Conditions, animate: boolean) {
  return home && theme === "dark" && !performance && foreground && !playing && animate;
}

export function HeroAtmosphere(props: Conditions) {
  const animate = useSyncExternalStore(subscribe, allowed, () => false);
  return canAnimate(props, animate) ? <div className="hero-atmosphere">
    <i className="sunbeams" />
    <i className="fall fall-left" /><i className="mist mist-left" />
    <i className="fall fall-right" /><i className="mist mist-right" />
    <i className="water-glint" /><Dust />
  </div> : null;
}

function Dust() {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = ref.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const resize = new ResizeObserver(() => {
      const dpr = Math.min(1.25, window.devicePixelRatio);
      canvas.width = Math.round(canvas.clientWidth * dpr);
      canvas.height = Math.round(canvas.clientHeight * dpr);
      ctx.scale(dpr, dpr);
    });
    resize.observe(canvas);
    let frame = 0, last = -100;
    const draw = (time: number) => {
      frame = requestAnimationFrame(draw);
      if (time - last < 1000 / 30 - 0.5) return;
      last = time;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      ctx.clearRect(0, 0, w, h);
      ctx.fillStyle = "#ffe6a0";
      for (let i = 0; i < 14; i++) {
        const t = (time / (12000 + i * 550) + i * 0.618) % 1;
        const x = w * (0.08 + 0.83 * ((i * 0.382) % 1)) + Math.sin(i + t * 5) * 9;
        ctx.globalAlpha = Math.sin(Math.PI * t) * 0.63;
        ctx.beginPath();
        ctx.arc(x, h * (1 - t), 0.75 + i % 3 * 0.35, 0, 2 * Math.PI);
        ctx.fill();
      }
    };
    frame = requestAnimationFrame(draw);
    return () => { cancelAnimationFrame(frame); resize.disconnect(); };
  }, []);
  return <canvas ref={ref} />;
}
