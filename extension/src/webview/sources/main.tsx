import "../results/results.css";
import "../docs/docs.css";
import "./sources.css";
import { createRoot } from "react-dom/client";
import { host } from "./api";
import { SourcesApp } from "./SourcesApp";

createRoot(document.getElementById("root")!).render(<SourcesApp host={host} />);
