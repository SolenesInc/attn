Pod::Spec.new do |s|
  s.name           = 'AttnTileView'
  s.version        = '0.0.0'
  s.summary        = 'A scripted tile drawn by Rune, as a native view'
  s.license        = 'MIT'
  s.author         = 'attn'
  s.homepage       = 'https://attn.codes'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '*.swift', 'attn_tile.h'
  s.public_header_files = 'attn_tile.h'
  s.frameworks = 'Metal', 'QuartzCore', 'CoreText', 'CoreGraphics', 'UIKit', 'PhotosUI', 'Foundation', 'Security'
  s.libraries = 'c++'
  library = File.expand_path('../build', __dir__)
  s.script_phases = [{
    name: 'Build the tile library',
    script: '"${PODS_TARGET_SRCROOT}/../build-library.sh" "${PLATFORM_NAME}"',
    execution_position: :before_compile,
    always_out_of_date: '1',
  }]
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES', 'SWIFT_COMPILATION_MODE' => 'wholemodule' }
  s.user_target_xcconfig = {
    'LIBRARY_SEARCH_PATHS' => "$(inherited) #{library}/$(PLATFORM_NAME)",
    'OTHER_LDFLAGS' => '$(inherited) -lattn_tile_mobile',
  }
end
