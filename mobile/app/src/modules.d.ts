declare module 'react-native/Libraries/TurboModule/TurboModuleRegistry' {
  export const get: <T>(name: string) => T | null
}
