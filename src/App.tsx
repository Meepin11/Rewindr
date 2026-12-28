import { useState } from "react";
import { StoreProvider, useStore } from "./lib/store";
import { Banners, Overlays, Sidebar, TitleBar, type Page } from "./components/Shell";
import { Library } from "./pages/Library";
import { SettingsPage } from "./pages/Settings";
import { Setup } from "./pages/Setup";
import { Spinner } from "./components/ui";

function Shell() {
  const { snap, loadError } = useStore();
  const [page, setPage] = useState<Page>("library");
  const [setupClosed, setSetupClosed] = useState(false);

  return (
    <div className="flex h-full flex-col">
      <TitleBar />
      <div className="flex min-h-0 flex-1">
        <Sidebar page={page} setPage={setPage} />
        <main className="flex min-w-0 flex-1 flex-col">
          {!snap ? (
            <div className="grid flex-1 place-items-center text-dim">
              {loadError ? (
                <div className="max-w-md text-center">
                  <div className="font-display text-lg font-semibold text-text">Rewind couldn't start its engine</div>
                  <p className="mt-2 text-[13px]">{loadError}</p>
                </div>
              ) : (
                <Spinner size={24} />
              )}
            </div>
          ) : (
            <>
              <Banners goSettings={() => setPage("settings")} onSettings={page === "settings"} />
              <div className="min-h-0 flex-1">{page === "library" ? <Library /> : <SettingsPage />}</div>
            </>
          )}
        </main>
      </div>
      <Overlays />
      {snap && !snap.settings.app.setupDone && !setupClosed && <Setup onDone={() => setSetupClosed(true)} />}
    </div>
  );
}

export default function App() {
  return (
    <StoreProvider>
      <Shell />
    </StoreProvider>
  );
}
