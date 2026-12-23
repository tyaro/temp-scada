import { paraglideVitePlugin } from "@inlang/paraglide-js";

export function localizationPlugin(rootPrefix = ".") {
  return paraglideVitePlugin({
    project: `${rootPrefix}/project.inlang`,
    outdir: `${rootPrefix}/src/lib/paraglide`,
    strategy: ["baseLocale"],
    emitTsDeclarations: true,
    outputStructure: "message-modules",
    // The same text for a build and the dev server. By default a build writes
    // `false` into the shared runtime.js, and a dev server running beside it
    // (e2e/operator-embed.spec.ts builds during the tests) hot-updates every
    // component that imports a message, closing what a test has open.
    isDevelopment: "import.meta.env?.DEV ?? false",
  });
}
