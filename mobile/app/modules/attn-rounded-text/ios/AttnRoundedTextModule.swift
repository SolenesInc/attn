import ExpoModulesCore

public class AttnRoundedTextModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AttnRoundedText")

    OnCreate { AttnRegisterRoundedText() }
  }
}
