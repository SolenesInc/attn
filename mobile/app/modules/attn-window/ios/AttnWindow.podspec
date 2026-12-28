Pod::Spec.new do |s|
  s.name           = 'AttnWindow'
  s.version        = '0.0.0'
  s.summary        = 'Keeps the app clear of the buttons of its iPad window'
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
