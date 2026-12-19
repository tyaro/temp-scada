import { paraglideVitePlugin } from "@inlang/paraglide-js";

export function localizationPlugin(rootPrefix = ".") {
  return paraglideVitePlugin({
    project: `${rootPrefix}/project.inlang`,
    outdir: `${rootPrefix}/src/lib/paraglide`,
    strategy: ["baseLocale"],
    emitTsDeclarations: true,
    outputStructure: "message-modules",
  });
}
