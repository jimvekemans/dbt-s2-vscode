// The harness imports golden Markdown as text (esbuild loader "text").
declare module "*.md" {
  const text: string;
  export default text;
}
