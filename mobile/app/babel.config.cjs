// babel-preset-expo strips types with Flow's stripper, which rejects
// TypeScript's `declare` class fields, so TypeScript's own runs first.
module.exports = (api) => {
  api.cache(true)
  const preset = require.resolve('babel-preset-expo', { paths: [require.resolve('expo/package.json')] })
  return {
    presets: [preset],
    overrides: [
      {
        test: (file) => file !== undefined && file.endsWith('.ts'),
        plugins: [
          [
            require.resolve('@babel/plugin-transform-typescript', { paths: [preset] }),
            { allowDeclareFields: true, allowNamespaces: true },
          ],
        ],
      },
    ],
  }
}
