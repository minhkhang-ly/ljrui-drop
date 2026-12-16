import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { RegionSnipper } from "./components/RegionSnipper";
import "./index.css";

const isSnipperMode =
  new URLSearchParams(window.location.search).get("mode") === "snipper";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {isSnipperMode ? <RegionSnipper /> : <App />}
  </React.StrictMode>,
);
