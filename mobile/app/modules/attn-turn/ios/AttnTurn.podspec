Pod::Spec.new do |s|
  s.name           = 'AttnTurn'
  s.version        = '0.0.0'
  s.summary        = 'A view that spins, or turns to an angle'
  s.license        = 'MIT'
  s.author         = 'attn'
  s.homepage       = 'https://attn.codes'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '**/*.swift'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES', 'SWIFT_COMPILATION_MODE' => 'wholemodule' }
end
