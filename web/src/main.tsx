import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import "./styles.css";

// Dev only: a stand-in wallet for browser checks (src/dev/mockWallet.ts).
// The whole branch is removed from production builds.
if (import.meta.env.DEV) {
  const q = new URLSearchParams(window.location.search);
  if (q.has("mockwallet")) sessionStorage.setItem("jlbrk.mockwallet", q.get("mockwallet") ?? "");
  const modes = sessionStorage.getItem("jlbrk.mockwallet");
  if (modes !== null) void import("./dev/mockWallet").then((m) => m.installMockWallet(modes));
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
