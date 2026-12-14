import "../results/results.css";
import "./docs.css";
import { createRoot } from "react-dom/client";
import { host } from "./api";
import { DocsApp } from "./DocsApp";

createRoot(document.getElementById("root")!).render(<DocsApp host={host} />);
