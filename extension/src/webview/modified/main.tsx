import "../results/results.css";
import "./modified.css";
import { createRoot } from "react-dom/client";
import { ModifiedApp } from "./ModifiedApp";

createRoot(document.getElementById("root")!).render(<ModifiedApp />);
