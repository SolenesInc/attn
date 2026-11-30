require 'xcodeproj'

ios, swift = ARGV
path = File.join(ios, 'attn.xcodeproj')
project = Xcodeproj::Project.open(path)
app = project.targets.find { |t| t.name == 'attn' }
target = project.targets.find { |t| t.name == 'attnProof' }
unless target
  target = project.new_target(:ui_test_bundle, 'attnProof', :ios, '16.0')
  target.add_dependency(app)
  group = project.new_group('attnProof', File.dirname(swift), :absolute)
  target.add_file_references([group.new_reference(swift)])
end
target.build_configurations.each do |c|
  c.build_settings.merge!(
    'PRODUCT_NAME' => 'attnProof',
    'PRODUCT_BUNDLE_IDENTIFIER' => 'codes.attn.mobile.proof',
    'TEST_TARGET_NAME' => 'attn',
    'SWIFT_VERSION' => '5.0',
    'GENERATE_INFOPLIST_FILE' => 'YES',
  )
end
project.save
scheme = Xcodeproj::XCScheme.new
scheme.add_build_target(app)
scheme.add_test_target(target)
scheme.test_action.build_configuration = 'Release'
scheme.save_as(path, 'attnProof', true)
