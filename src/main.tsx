import { StrictMode } from "react"
import { createRoot } from "react-dom/client"

import { TooltipProvider } from "@/components/ui/tooltip"
import App from "./App"
import "./index.css"

async function boot() {
  if (import.meta.env.VITE_DEMO === "true") {
    const { installDemoMode } = await import("./lib/demoMode")
    installDemoMode()
  }

  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <TooltipProvider>
        <App />
      </TooltipProvider>
    </StrictMode>
  )
}

void boot()
