package claudesdk

// ErrorKind is an error as the SDK's caller sees it, without its message text: the error's name, the class it is an
// instance of when that is not Error itself, and its data fields, such as errorClass and exitCode.
type ErrorKind struct {
	Name       string
	InstanceOf string
	Fields     Record[any]
}

// KindError is an error the port can name the SDK's kind for.
type KindError interface {
	error
	Kind() ErrorKind
}
