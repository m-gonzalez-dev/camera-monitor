const paths = {
  single: "M4 5h16v14H4z",
  split: "M4 5h16v14H4zM12 5v14",
  expand: "M9 4H4v5m11-5h5v5m0 6v5h-5m-11-5v5h5",
  refresh: "M20 7v5h-5M4 17v-5h5M5.5 9a7 7 0 0 1 11.7-3L20 12M4 12l2.8 6A7 7 0 0 0 18.5 15",
  play: "M8 5l12 7-12 7z",
  stop: "M6 6h12v12H6z",
  photo: "M3 7h4l2-3h6l2 3h4v13H3zM15 13a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  settings: "M4 6h5m4 0h7M4 12h10m4 0h2M4 18h3m4 0h9M9 4v4m5 2v4m-7 2v4",
  video: "M3 6h13v12H3zM16 10l5-3v10l-5-3",
  move: "M12 3v18M3 12h18M9 6l3-3 3 3m-6 12 3 3 3-3M6 9l-3 3 3 3m12-6 3 3-3 3",
  up: "m6 14 6-6 6 6",
  down: "m6 10 6 6 6-6",
  left: "m14 6-6 6 6 6",
  right: "m10 6 6 6-6 6",
};

export function MonitorIcon({ name }: { name: keyof typeof paths }) {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor"
      strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={paths[name]} />
    </svg>
  );
}
