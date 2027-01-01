module greetings
contains
  function greet(name) result(msg)
    character(len=*), intent(in) :: name
    character(len=:), allocatable :: msg
    msg = "Hello " // name
  end function greet
end module greetings
