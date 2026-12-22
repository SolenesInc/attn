Pod::Spec.new do |s|
  s.name           = 'AttnRoundedText'
  s.version        = '0.0.0'
  s.summary        = 'Rounded backgrounds behind runs of React Native text'
  s.license        = 'MIT'
  s.author         = 'attn'
  s.homepage       = 'https://attn.codes'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '*.{h,mm,swift}'
  s.public_header_files = 'AttnRoundedText.h'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES', 'SWIFT_COMPILATION_MODE' => 'wholemodule' }
  install_modules_dependencies(s)
end
